//! HTTPS artifact download, digest, and safe archive extraction.

use crate::locator::{self, sha256_hex};
use reqwest::blocking::{Client, Response};
use reqwest::header::{
    HeaderMap, HeaderValue, ETAG, IF_MODIFIED_SINCE, IF_NONE_MATCH, LAST_MODIFIED,
};
use reqwest::redirect::{Action, Attempt, Policy};
use reqwest::StatusCode;
use std::sync::Mutex;
use std::time::Duration;

const FETCH_TIMEOUT: Duration = Duration::from_secs(120);
/// An unreachable host fails in seconds instead of holding the sync for the
/// whole download timeout.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_REDIRECTS: usize = 5;
const MAX_DOWNLOAD_BYTES: u64 = 50 * 1024 * 1024;
/// Files and folders together; `validate_catalog_tree` holds files to
/// `MAX_SOURCE_FILES` once the archive is out.
/// The most a tar stream may decompress to: the file bytes plus headers,
/// padding, and long names.

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ArtifactValidators {
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DownloadedBytes {
    pub bytes: Vec<u8>,
    pub digest: String,
    pub validators: ArtifactValidators,
}

/// Downloads the artifact. With `cached` validators the request is
/// conditional, and `Ok(None)` means the server answered 304 Not Modified.
pub fn download_artifact(
    url: &str,
    cached: Option<&ArtifactValidators>,
) -> Result<Option<DownloadedBytes>, String> {
    let target = fetch_url(url)?;
    let client = client()?;
    let response = crate::marketplace::send(&target, || {
        let mut request = client.get(&target);
        if let Some(cached) = cached {
            if let Some(etag) = &cached.etag {
                request = request.header(IF_NONE_MATCH, etag);
            }
            if let Some(modified) = &cached.last_modified {
                request = request.header(IF_MODIFIED_SINCE, modified);
            }
        }
        crate::marketplace::authorize(request, &target)
    })?;
    if cached.is_some() && response.status() == StatusCode::NOT_MODIFIED {
        return Ok(None);
    }
    let response = require_success(response, "Could not download the artifact")?;
    let validators = validators_from_headers(response.headers());
    if let Some(length) = response.content_length() {
        if length > MAX_DOWNLOAD_BYTES {
            return Err("The artifact is larger than the 50 MB download limit.".to_string());
        }
    }
    let mut bytes = Vec::new();
    let mut reader = response;
    let mut buffer = [0_u8; 8192];
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|error| format!("Could not download the artifact: {error}"))?;
        if read == 0 {
            break;
        }
        let next = bytes
            .len()
            .checked_add(read)
            .ok_or_else(|| "The artifact is larger than the 50 MB download limit.".to_string())?;
        if next as u64 > MAX_DOWNLOAD_BYTES {
            return Err("The artifact is larger than the 50 MB download limit.".to_string());
        }
        bytes.extend_from_slice(&buffer[..read]);
    }
    let digest = sha256_hex(&bytes);
    Ok(Some(DownloadedBytes {
        bytes,
        digest,
        validators,
    }))
}

pub use agent_plugins_package::archive::extract_source_archive;
use std::io::Read;
pub static CLIENT: Mutex<Option<Client>> = Mutex::new(None);

fn client() -> Result<Client, String> {
    crate::marketplace::cached_client(&CLIENT, |builder| {
        builder
            .timeout(FETCH_TIMEOUT)
            .connect_timeout(CONNECT_TIMEOUT)
            .redirect(Policy::custom(redirect_policy))
            .build()
    })
}

fn redirect_policy(attempt: Attempt<'_>) -> Action {
    if attempt.previous().len() >= MAX_REDIRECTS {
        return attempt.error("The artifact URL redirected more than 5 times.");
    }
    match allowed_redirect_url(attempt.url().as_str()) {
        Ok(()) => attempt.follow(),
        Err(error) => attempt.error(error),
    }
}

fn allowed_redirect_url(url: &str) -> Result<(), String> {
    #[cfg(test)]
    {
        if is_loopback_http(url) {
            return Ok(());
        }
    }
    locator::canonicalize_artifact_url(url).map(|_| ())
}

fn fetch_url(url: &str) -> Result<String, String> {
    #[cfg(test)]
    {
        if is_loopback_http(url) {
            return Ok(url.to_string());
        }
    }
    locator::canonicalize_artifact_url(url)
}

#[cfg(test)]
fn is_loopback_http(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|parsed| {
        parsed.scheme() == "http"
            && parsed.username().is_empty()
            && parsed.password().is_none()
            && parsed
                .host_str()
                .is_some_and(|host| host == "127.0.0.1" || host == "localhost" || host == "[::1]")
    })
}

/// True when a refresh error means the artifact no longer exists at its URL
/// (HTTP 404 or 410), as opposed to a transient failure.
pub fn is_gone(message: &str) -> bool {
    message.contains("HTTP 404") || message.contains("HTTP 410")
}

/// True when the request never reached the server: the connection was
/// refused, the name did not resolve, the connect timed out, or Windows could
/// not reach a domain controller to sign the request.
pub fn is_connect_failure(message: &str) -> bool {
    message.contains(crate::marketplace::CONNECT_FAILURE)
        || message.contains(crate::host_identity::NO_DOMAIN_CONTROLLER)
}

/// True when the server was not reached or did not answer in time.
pub fn is_unreachable(message: &str) -> bool {
    is_connect_failure(message) || message.contains(crate::marketplace::TIMED_OUT)
}

/// True when the failure is worth trying again later: the server was not
/// reached, was too slow, was overloaded, or asked the client to back off.
pub fn is_transient(message: &str) -> bool {
    is_unreachable(message) || server_busy(message)
}

/// True when the server answered, but was failing or asked the client to back
/// off. The machine is online, so this is not reported as being offline.
pub fn server_busy(message: &str) -> bool {
    message.contains("(HTTP 5") || message.contains("(HTTP 429")
}

/// The status code stays in the text (`is_gone` and `is_transient` read it);
/// the server's problem title or the bare status follows it.
fn require_success(response: Response, operation: &str) -> Result<Response, String> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let url = response.url().to_string();
    Err(format!(
        "{operation} (HTTP {}): {}",
        status.as_u16(),
        crate::marketplace::failure(&url, response)
    ))
}

fn validators_from_headers(headers: &HeaderMap) -> ArtifactValidators {
    ArtifactValidators {
        etag: header_text(headers.get(ETAG)),
        last_modified: header_text(headers.get(LAST_MODIFIED)),
    }
}

fn header_text(value: Option<&HeaderValue>) -> Option<String> {
    value
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Cursor;
    use std::path::{Path, PathBuf};
    const MAX_TAR_STREAM_BYTES: u64 = 2 * crate::sources::MAX_SOURCE_BYTES;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use std::thread;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    fn source_tree() -> (tempfile::TempDir, PathBuf) {
        let root = tempfile::tempdir().expect("tree");
        let skill = root.path().join("skills/review");
        fs::create_dir_all(&skill).expect("skill");
        fs::write(
            skill.join("SKILL.md"),
            "---\nname: review\ndescription: Reviews code\n---\nBody\n",
        )
        .expect("skill");
        fs::write(
            root.path().join("agent-plugins.json"),
            r#"{
              "version": 2,
              "source": { "id": "acme", "name": "Acme", "description": "Test source" },
              "packages": [{
                "id": "review",
                "components": [{"kind": "skill", "path": "skills/review"}]
              }]
            }"#,
        )
        .expect("manifest");
        (root, skill)
    }

    fn zip_bytes(root: &Path, prefix: Option<&str>) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut cursor);
            let options =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            add_zip_tree(&mut zip, root, root, prefix, options);
            zip.finish().expect("zip");
        }
        cursor.into_inner()
    }

    fn add_zip_tree(
        zip: &mut ZipWriter<&mut Cursor<Vec<u8>>>,
        root: &Path,
        directory: &Path,
        prefix: Option<&str>,
        options: SimpleFileOptions,
    ) {
        let mut entries = fs::read_dir(directory)
            .expect("read")
            .collect::<Result<Vec<_>, _>>()
            .expect("entries");
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            let path = entry.path();
            let relative = path.strip_prefix(root).expect("relative");
            let name = match prefix {
                Some(prefix) => Path::new(prefix).join(relative),
                None => relative.to_path_buf(),
            };
            let name = name.to_str().expect("utf-8").replace('\\', "/");
            if path.is_dir() {
                zip.add_directory(format!("{name}/"), options).expect("dir");
                add_zip_tree(zip, root, &path, prefix, options);
            } else {
                zip.start_file(name, options).expect("file");
                zip.write_all(&fs::read(&path).expect("read file"))
                    .expect("write");
            }
        }
    }

    fn zip_with_name(name: &str) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut cursor);
            zip.start_file(
                name,
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
            )
            .expect("start");
            zip.write_all(b"nope").expect("write");
            zip.finish().expect("finish");
        }
        cursor.into_inner()
    }

    #[test]
    fn zip_slip_is_rejected() {
        let destination = tempfile::tempdir().expect("dest");
        let error = extract_source_archive(&zip_with_name("../evil.txt"), destination.path())
            .expect_err("zip-slip");
        assert!(
            error.contains("unsafe") || error.contains("parent-directory"),
            "{error}"
        );
        assert!(!destination.path().join("evil.txt").exists());
    }

    #[test]
    fn zip_parent_paths_are_rejected() {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut cursor);
            zip.start_file(
                "ok/../../evil.txt",
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
            )
            .expect("start");
            zip.write_all(b"nope").expect("write");
            zip.finish().expect("finish");
        }
        let destination = tempfile::tempdir().expect("dest");
        let error =
            extract_source_archive(&cursor.into_inner(), destination.path()).expect_err("parent");
        assert!(
            error.contains("unsafe") || error.contains("parent-directory"),
            "{error}"
        );
        assert!(!destination.path().join("evil.txt").exists());
    }

    #[test]
    fn single_directory_archives_unwrap() {
        let (tree, _) = source_tree();
        let bytes = zip_bytes(tree.path(), Some("repo-main"));
        let destination = tempfile::tempdir().expect("dest");
        extract_source_archive(&bytes, destination.path()).expect("extract");
        assert!(destination.path().join("agent-plugins.json").is_file());
        assert!(destination.path().join("skills/review/SKILL.md").is_file());
        assert!(!destination.path().join("repo-main").exists());
    }

    #[test]
    fn zip_entries_cannot_inflate_past_their_declared_size() {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut cursor);
            zip.start_file(
                "big.txt",
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
            )
            .expect("start");
            zip.write_all(&vec![0; 8 * 1024 * 1024]).expect("write");
            zip.finish().expect("finish");
        }
        let mut bytes = cursor.into_inner();
        // Declare one byte in the local header and the central directory.
        bytes[22..26].copy_from_slice(&1_u32.to_le_bytes());
        let central = bytes
            .windows(4)
            .position(|window| window == b"PK\x01\x02")
            .expect("central directory");
        bytes[central + 24..central + 28].copy_from_slice(&1_u32.to_le_bytes());
        let destination = tempfile::tempdir().expect("dest");
        let error = extract_source_archive(&bytes, destination.path()).expect_err("bomb");
        assert!(error.contains("larger than it declares"), "{error}");
        let written = fs::metadata(destination.path().join("big.txt")).map_or(0, |m| m.len());
        assert!(written <= 2, "{written} bytes written");
    }

    #[test]
    fn tar_gz_streams_stop_at_the_bound() {
        let mut header = tar::Header::new_gnu();
        header.set_path("././@LongLink").expect("path");
        header.set_entry_type(tar::EntryType::GNULongName);
        header.set_size(MAX_TAR_STREAM_BYTES + 1);
        header.set_cksum();
        // Repeat one sync-flushed block of zeros instead of deflating the
        // whole stream, which is slow in a debug build.
        let mut compress = flate2::Compress::new(flate2::Compression::fast(), false);
        let mut deflate = |input: &[u8]| {
            let mut output = Vec::with_capacity(input.len() + 1024);
            compress
                .compress_vec(input, &mut output, flate2::FlushCompress::Sync)
                .expect("deflate");
            output
        };
        let mut bytes = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff];
        bytes.extend(deflate(header.as_bytes()));
        let chunk = 1024 * 1024;
        let zeros = deflate(&vec![0; chunk]);
        for _ in 0..=MAX_TAR_STREAM_BYTES / chunk as u64 {
            bytes.extend_from_slice(&zeros);
        }
        let destination = tempfile::tempdir().expect("dest");
        let error = extract_source_archive(&bytes, destination.path()).expect_err("bomb");
        assert!(error.contains("beyond 50 MB"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn extraction_keeps_executable_bits() {
        use std::os::unix::fs::PermissionsExt as _;
        let (tree, skill) = source_tree();
        let script = skill.join("x.sh");
        fs::write(&script, "#!/bin/sh\n").expect("script");
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("chmod");
        let zip = crate::staging::zip_tree(tree.path()).expect("zip");
        let mut builder = tar::Builder::new(Vec::new());
        builder.mode(tar::HeaderMode::Complete);
        builder.append_dir_all("repo", tree.path()).expect("tar");
        let tar = builder.into_inner().expect("tar");
        for bytes in [zip, tar] {
            let destination = tempfile::tempdir().expect("dest");
            extract_source_archive(&bytes, destination.path()).expect("extract");
            let mode = fs::metadata(destination.path().join("skills/review/x.sh"))
                .expect("x.sh")
                .permissions()
                .mode();
            assert_ne!(mode & 0o111, 0, "{mode:o}");
            let plain = fs::metadata(destination.path().join("agent-plugins.json"))
                .expect("manifest")
                .permissions()
                .mode();
            assert_eq!(plain & 0o111, 0, "{plain:o}");
        }
    }

    #[test]
    fn json_payload_is_rejected_as_a_package_archive() {
        let destination = tempfile::tempdir().expect("dest");
        assert!(
            extract_source_archive(br#"{"version":1}"#, destination.path())
                .expect_err("json")
                .contains("not a package archive")
        );
    }

    struct Recorded {
        gets: usize,
    }

    fn serve_fixture(
        body: Vec<u8>,
        etag: Option<&'static str>,
        last_modified: Option<&'static str>,
    ) -> (String, Arc<Mutex<Recorded>>, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let address = listener.local_addr().expect("addr");
        let recorded = Arc::new(Mutex::new(Recorded { gets: 0 }));
        let counts = Arc::clone(&recorded);
        let handle = thread::spawn(move || {
            listener.set_nonblocking(false).expect("blocking");
            for _ in 0..8 {
                let Ok((stream, _)) = listener.accept() else {
                    break;
                };
                let mut reader = BufReader::new(stream);
                let mut request = String::new();
                if reader.read_line(&mut request).is_err() {
                    continue;
                }
                let mut line = String::new();
                let mut if_none_match = None;
                while reader.read_line(&mut line).is_ok() {
                    if line == "\r\n" || line == "\n" {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':') {
                        if name.eq_ignore_ascii_case("if-none-match") {
                            if_none_match = Some(value.trim().to_string());
                        }
                    }
                    line.clear();
                }
                let method = request.split_whitespace().next().unwrap_or("");
                {
                    let mut counts = counts.lock().expect("lock");
                    if method == "GET" {
                        counts.gets += 1;
                    }
                }
                let mut stream = reader.into_inner();
                if etag.is_some() && if_none_match.as_deref() == etag {
                    let _ = stream.write_all(
                        b"HTTP/1.1 304 Not Modified\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                    continue;
                }
                let mut headers = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n",
                    body.len()
                );
                if let Some(etag) = etag {
                    headers.push_str(&format!("ETag: {etag}\r\n"));
                }
                if let Some(last_modified) = last_modified {
                    headers.push_str(&format!("Last-Modified: {last_modified}\r\n"));
                }
                headers.push_str("\r\n");
                let _ = stream.write_all(headers.as_bytes());
                if method == "GET" {
                    let _ = stream.write_all(&body);
                }
                let _ = stream.flush();
            }
        });
        (
            format!("http://127.0.0.1:{}/source.zip", address.port()),
            recorded,
            handle,
        )
    }

    #[test]
    fn digest_changes_when_payload_changes() {
        let (tree, _) = source_tree();
        let first = zip_bytes(tree.path(), None);
        fs::write(tree.path().join("extra.txt"), "changed").expect("change");
        let second = zip_bytes(tree.path(), None);
        let (url, _, _) = serve_fixture(first.clone(), None, None);
        let downloaded = download_artifact(&url, None)
            .expect("download")
            .expect("body");
        assert_eq!(downloaded.digest, sha256_hex(&first));
        assert_ne!(downloaded.digest, sha256_hex(&second));
    }

    #[test]
    fn etag_and_last_modified_short_circuit() {
        let (tree, _) = source_tree();
        let body = zip_bytes(tree.path(), None);
        let (url, counts, _) =
            serve_fixture(body, Some("\"abc\""), Some("Wed, 21 Oct 2015 07:28:00 GMT"));
        let first = download_artifact(&url, None).expect("get").expect("body");
        assert_eq!(first.validators.etag.as_deref(), Some("\"abc\""));
        assert_eq!(
            download_artifact(&url, Some(&first.validators)).expect("conditional"),
            None,
            "a matching If-None-Match is answered with 304"
        );
        assert_eq!(counts.lock().expect("lock").gets, 2);
    }

    #[test]
    fn overloaded_servers_are_retried_after_retry_after() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let address = listener.local_addr().expect("addr");
        thread::spawn(move || {
            for status in [
                "503 Service Unavailable\r\nRetry-After: 0",
                "200 OK\r\nETag: \"v\"",
            ] {
                let Ok((stream, _)) = listener.accept() else {
                    return;
                };
                let mut reader = BufReader::new(stream);
                let mut line = String::new();
                while reader.read_line(&mut line).is_ok_and(|read| read > 2) {
                    line.clear();
                }
                let _ = reader.into_inner().write_all(
                    format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .as_bytes(),
                );
            }
        });
        let downloaded = download_artifact(&format!("http://{address}/source.zip"), None)
            .expect("retried")
            .expect("body");
        assert_eq!(downloaded.validators.etag.as_deref(), Some("\"v\""));
    }

    #[test]
    fn failures_keep_the_status_for_classification() {
        let closed = TcpListener::bind("127.0.0.1:0").expect("bind");
        let dead = format!("http://{}/gone.zip", closed.local_addr().expect("addr"));
        drop(closed);
        let error = download_artifact(&dead, None).expect_err("refused");
        assert!(is_connect_failure(&error), "{error}");
        assert!(is_transient(&error));
        assert!(is_gone("Could not download the artifact (HTTP 404): x"));
        assert!(!is_transient(
            "Could not download the artifact (HTTP 404): x"
        ));
        assert!(is_transient(
            "Could not download the artifact (HTTP 503): x"
        ));
    }

    #[test]
    fn requests_share_one_client_until_reset() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!("http://{}/source.zip", listener.local_addr().expect("addr"));
        let connections = Arc::new(Mutex::new(0));
        let accepted = Arc::clone(&connections);
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { return };
                *accepted.lock().expect("lock") += 1;
                thread::spawn(move || {
                    let mut reader = BufReader::new(stream);
                    let mut line = String::new();
                    loop {
                        line.clear();
                        match reader.read_line(&mut line) {
                            Ok(0) | Err(_) => return,
                            Ok(_) if line == "\r\n" => {
                                let _ = reader
                                    .get_mut()
                                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
                            }
                            Ok(_) => {}
                        }
                    }
                });
            }
        });
        download_artifact(&url, None).expect("first");
        download_artifact(&url, None).expect("second");
        assert_eq!(
            *connections.lock().expect("lock"),
            1,
            "one pooled connection"
        );
        crate::marketplace::reset_http_clients();
        download_artifact(&url, None).expect("after reset");
        assert_eq!(*connections.lock().expect("lock"), 2, "a fresh client");
    }

    #[test]
    fn an_unreachable_domain_controller_is_offline() {
        let error = format!(
            "{} (Windows code 0x80090311 for HTTP/marketplace.example.com)",
            crate::host_identity::NO_DOMAIN_CONTROLLER
        );
        assert!(is_connect_failure(&error));
        assert!(is_unreachable(&error));
        assert_eq!(
            crate::ipc_error::IpcError::from(error).kind,
            crate::ipc_error::IpcErrorKind::Offline
        );
    }
}
