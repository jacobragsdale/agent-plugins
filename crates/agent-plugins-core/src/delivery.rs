//! Direct per-package delivery from the V2 marketplace.
//!
//! - `GET /api/v2/catalog` lists every package version the caller may see.
//!   It is fetched with `If-None-Match` and kept at
//!   `<cache>/agent-plugins/catalog.json`, so an unchanged catalog costs a 304.
//! - Each version's archive is fetched only to install or update it, checked
//!   against the catalog's SHA-256 `archiveDigest`, extracted with the
//!   zip-safety and size limits of [`crate::artifact`], unwrapped from a single
//!   top-level folder, and kept immutable at
//!   `<cache>/agent-plugins/packages/<ns>/<pkg>/<version>/`.

use crate::artifact::{download_artifact, extract_source_archive, ArtifactValidators};
use crate::fs_retry;
use crate::manifest::Deprecation;
use crate::package::{read_marketplace_package, PackageSnapshot};
use crate::paths::SystemPaths;
use crate::sources::temporary_path;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

const CATALOG_FILE: &str = "catalog.json";
const CATALOG_ETAG_FILE: &str = "catalog.etag";

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Catalog {
    pub generated_at: Option<String>,
    pub packages: Vec<CatalogPackage>,
    pub bundles: Vec<CatalogBundle>,
    pub starter_kits: Vec<StarterKit>,
    pub onboarding_bundle: Option<String>,
    pub revoked: Vec<String>,
}

impl Catalog {
    pub fn package(&self, id: &str) -> Option<&CatalogPackage> {
        self.packages.iter().find(|package| package.id == id)
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CatalogPackage {
    pub id: String,
    pub namespace: String,
    pub package_id: String,
    pub kind: String,
    pub name: String,
    pub description: String,
    pub version: String,
    pub archive_digest: String,
    pub archive_url: String,
    pub tags: Vec<String>,
    pub publisher: Option<Publisher>,
    pub team_name: Option<String>,
    pub components: Vec<ComponentFacts>,
    pub mcp_servers: Vec<McpServerFacts>,
    pub trust_tier: Option<String>,
    pub provenance: Option<Provenance>,
    pub deprecated: Option<Deprecation>,
    pub installs: u64,
    pub active_users: u64,
    pub published_at: Option<String>,
    pub restricted: bool,
    pub shared_with_you: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Publisher {
    pub account: String,
    pub display_name: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ComponentFacts {
    pub kind: String,
    pub name: String,
    pub description: Option<String>,
    pub transport: Option<String>,
}

/// What the server read from a package's MCP server, without its values.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct McpServerFacts {
    pub name: String,
    pub transport: String,
    pub url: Option<String>,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub auth: Option<String>,
    pub runtime: Option<String>,
    pub header_names: Vec<String>,
    pub env: Vec<EnvFact>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EnvFact {
    pub name: String,
    #[serde(default = "required_by_default")]
    pub required: bool,
    pub secret: bool,
    pub description: Option<String>,
    pub help_url: Option<String>,
}

fn required_by_default() -> bool {
    true
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Provenance {
    pub source_repo_url: Option<String>,
    pub source_branch: Option<String>,
    pub source_path: Option<String>,
    pub source_commit: Option<String>,
    pub managed_by_git: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CatalogBundle {
    pub id: String,
    pub namespace: String,
    pub bundle_id: String,
    pub name: String,
    pub description: String,
    pub members: Vec<String>,
    pub composition: Composition,
    pub restricted: bool,
    pub shared_with_you: bool,
    pub updated_at: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Composition {
    pub skills: u32,
    pub mcp_servers: u32,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StarterKit {
    pub namespace: String,
    pub team_name: Option<String>,
    pub bundle: String,
}

/// One version from `GET /api/v2/packages/{ns}/{pkg}`, for installing a
/// version other than the catalog's current one.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct VersionDetail {
    version: String,
    archive_digest: String,
    yanked: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PackageDetail {
    versions: Vec<VersionDetail>,
}

fn cache_root(paths: &SystemPaths) -> PathBuf {
    paths.cache.join("agent-plugins")
}

/// The catalog as last fetched, for offline loads.
pub fn cached_catalog(paths: &SystemPaths) -> Option<Catalog> {
    let bytes = fs::read(cache_root(paths).join(CATALOG_FILE)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Fetches the catalog from `base`, sending the cached copy's ETag; a 304
/// returns the cached copy. The ETag is kept only beside the copy it vouches
/// for, so a failed cache write never lets a 304 revive an older catalog.
pub fn fetch_catalog(paths: &SystemPaths, base: &str) -> Result<Catalog, String> {
    let root = cache_root(paths);
    let cached = cached_catalog(paths);
    let etag = cached
        .as_ref()
        .and_then(|_| fs::read_to_string(root.join(CATALOG_ETAG_FILE)).ok())
        .map(|etag| etag.trim().to_string())
        .filter(|etag| !etag.is_empty());
    let validators = etag.map(|etag| ArtifactValidators {
        etag: Some(etag),
        last_modified: None,
    });
    let url = format!("{}/api/v2/catalog", base.trim_end_matches('/'));
    match download_artifact(&url, validators.as_ref())? {
        None => cached.ok_or_else(|| "The catalog cache disappeared.".to_string()),
        Some(downloaded) => {
            let catalog =
                serde_json::from_slice::<Catalog>(&downloaded.bytes).map_err(|error| {
                    format!("The marketplace answered {url} with an unreadable catalog: {error}")
                })?;
            store_catalog(
                &root,
                &downloaded.bytes,
                downloaded.validators.etag.as_deref(),
            );
            Ok(catalog)
        }
    }
}

fn store_catalog(root: &Path, bytes: &[u8], etag: Option<&str>) {
    let etag_file = root.join(CATALOG_ETAG_FILE);
    let saved = fs::create_dir_all(root)
        .and_then(|()| fs_retry::replace_file(&root.join(CATALOG_FILE), bytes))
        .map_err(|error| eprintln!("Could not save the marketplace catalog: {error}"))
        .is_ok();
    match etag.filter(|_| saved) {
        Some(etag) => {
            let _ = fs_retry::replace_file(&etag_file, etag.as_bytes());
        }
        None => {
            let _ = fs::remove_file(etag_file);
        }
    }
}

/// `<cache>/agent-plugins/packages/<ns>/<pkg>/<version>/`.
pub fn package_root(paths: &SystemPaths, id: &str, version: &str) -> Result<PathBuf, String> {
    let (namespace, package_id) = split_id(id)?;
    validate_version(version)?;
    Ok(cache_root(paths)
        .join("packages")
        .join(namespace)
        .join(package_id)
        .join(version))
}

/// Versions are `1.2.0`-style; dots are allowed, path separators are not.
fn validate_version(version: &str) -> Result<(), String> {
    let valid = !version.is_empty()
        && version.len() <= 64
        && !version.starts_with('.')
        && version
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'+'));
    if valid {
        Ok(())
    } else {
        Err(format!("{version} is not a valid package version."))
    }
}

pub fn split_id(id: &str) -> Result<(&str, &str), String> {
    let (namespace, package_id) = id
        .split_once('/')
        .ok_or_else(|| format!("{id} is not a package id such as data-team/warehouse."))?;
    crate::manifest::validate_source_id(namespace)
        .map_err(|_| format!("{id} is not a package id such as data-team/warehouse."))?;
    crate::manifest::validate_package_id(package_id, "package")
        .map_err(|_| format!("{id} is not a package id such as data-team/warehouse."))?;
    Ok((namespace, package_id))
}

fn digest_marker(root: &Path) -> PathBuf {
    let mut name = root.file_name().unwrap_or_default().to_os_string();
    name.push(".sha256");
    root.with_file_name(name)
}

/// The cached package root for `id@version`, when an archive with
/// `archive_digest` was already extracted there.
pub fn cached_package(
    paths: &SystemPaths,
    id: &str,
    version: &str,
    archive_digest: &str,
) -> Option<PackageSnapshot> {
    let root = package_root(paths, id, version).ok()?;
    let marker = fs::read_to_string(digest_marker(&root)).ok()?;
    if marker.trim() != archive_digest || archive_digest.is_empty() {
        return None;
    }
    let (namespace, package_id) = split_id(id).ok()?;
    read_marketplace_package(&root, namespace, package_id, version, archive_digest).ok()
}

/// The package at `id@version`, from the cache or else downloaded from
/// `archive_url` (absolute, or relative to `base`) and checked against
/// `archive_digest`.
pub fn fetch_package(
    paths: &SystemPaths,
    base: &str,
    id: &str,
    version: &str,
    archive_url: &str,
    archive_digest: &str,
) -> Result<PackageSnapshot, String> {
    if let Some(package) = cached_package(paths, id, version, archive_digest) {
        return Ok(package);
    }
    let (namespace, package_id) = split_id(id)?;
    let root = package_root(paths, id, version)?;
    let url = absolute_url(base, archive_url);
    let downloaded = download_artifact(&url, None)?
        .ok_or_else(|| format!("{url} answered Not Modified to an unconditional request."))?;
    if !downloaded.digest.eq_ignore_ascii_case(archive_digest) {
        return Err(format!(
            "The archive for {id} {version} does not match the marketplace's digest (expected {archive_digest}, got {}); it was not installed.",
            downloaded.digest
        ));
    }
    let parent = root
        .parent()
        .ok_or_else(|| format!("{} has no parent.", root.display()))?;
    fs::create_dir_all(parent)
        .map_err(|error| format!("Could not create {}: {error}", parent.display()))?;
    let staging = temporary_path(parent, "package-extracting");
    let extracted = extract_source_archive(&downloaded.bytes, &staging).and_then(|()| {
        read_marketplace_package(&staging, namespace, package_id, version, archive_digest)
    });
    if let Err(error) = extracted {
        let _ = fs_retry::remove_dir_all(&staging);
        return Err(error);
    }
    // A cached root that no longer matches (the marker is missing or names
    // another digest) is replaced; one that does was returned above.
    if root.exists() {
        fs_retry::remove_dir_all(&root)
            .map_err(|error| format!("Could not replace {}: {error}", root.display()))?;
    }
    fs_retry::rename(&staging, &root).map_err(|error| {
        let _ = fs_retry::remove_dir_all(&staging);
        format!("Could not store {}: {error}", root.display())
    })?;
    fs_retry::replace_file(&digest_marker(&root), archive_digest.as_bytes())
        .map_err(|error| format!("Could not record the digest of {}: {error}", root.display()))?;
    read_marketplace_package(&root, namespace, package_id, version, archive_digest)
}

fn absolute_url(base: &str, url: &str) -> String {
    if url.starts_with("https://") || url.starts_with("http://") {
        url.to_string()
    } else {
        format!(
            "{}/{}",
            base.trim_end_matches('/'),
            url.trim_start_matches('/')
        )
    }
}

/// The archive URL and digest of `id@version` when it is not the catalog's
/// current version: from the package detail, refusing a yanked version.
pub fn version_archive(base: &str, id: &str, version: &str) -> Result<(String, String), String> {
    let (namespace, package_id) = split_id(id)?;
    let url = format!(
        "{}/api/v2/packages/{namespace}/{package_id}",
        base.trim_end_matches('/')
    );
    let downloaded = download_artifact(&url, None)?
        .ok_or_else(|| format!("{url} answered Not Modified to an unconditional request."))?;
    let detail = serde_json::from_slice::<PackageDetail>(&downloaded.bytes).map_err(|error| {
        format!("The marketplace answered {url} with something unreadable: {error}")
    })?;
    let entry = detail
        .versions
        .into_iter()
        .find(|entry| entry.version == version)
        .ok_or_else(|| format!("{id} has no version {version}."))?;
    if entry.yanked {
        return Err(format!("{id} {version} was withdrawn by its publisher."));
    }
    Ok((
        format!("/api/v2/packages/{namespace}/{package_id}/versions/{version}/archive"),
        entry.archive_digest,
    ))
}

/// Removes cached versions of packages that are neither installed nor the
/// catalog's current version, so the cache does not grow without bound.
pub fn prune_package_cache(paths: &SystemPaths, keep: &[(String, String)]) {
    let packages = cache_root(paths).join("packages");
    let Ok(namespaces) = fs::read_dir(&packages) else {
        return;
    };
    for namespace in namespaces.flatten() {
        let Ok(package_dirs) = fs::read_dir(namespace.path()) else {
            continue;
        };
        for package in package_dirs.flatten() {
            let id = format!(
                "{}/{}",
                namespace.file_name().to_string_lossy(),
                package.file_name().to_string_lossy()
            );
            let Ok(versions) = fs::read_dir(package.path()) else {
                continue;
            };
            for version in versions.flatten() {
                let name = version.file_name().to_string_lossy().to_string();
                let version_name = name.strip_suffix(".sha256").unwrap_or(&name);
                if name.starts_with('.') {
                    continue;
                }
                let kept = keep
                    .iter()
                    .any(|(keep_id, keep_version)| *keep_id == id && keep_version == version_name);
                if kept {
                    continue;
                }
                let path = version.path();
                let removed = if path.is_dir() {
                    fs_retry::remove_dir_all(&path)
                } else {
                    fs_retry::remove_file(&path)
                };
                if let Err(error) = removed {
                    eprintln!("Could not remove {}: {error}", path.display());
                }
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::package::tests::write_package;
    use std::collections::BTreeMap;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    pub(crate) struct Route {
        pub body: Vec<u8>,
        pub etag: Option<String>,
    }

    /// Requests per path: `(all, answered 304)`.
    pub(crate) type Hits = Arc<Mutex<BTreeMap<String, (usize, usize)>>>;

    /// A loopback HTTP server answering each path from `routes` (which a
    /// test may change while it runs), with 304 for a matching ETag. Counts
    /// the requests per path.
    pub(crate) fn serve(routes: Arc<Mutex<BTreeMap<String, Route>>>) -> (String, Hits) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let hits = Arc::new(Mutex::new(BTreeMap::<String, (usize, usize)>::new()));
        let counted = Arc::clone(&hits);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { break };
                let mut reader = BufReader::new(stream);
                let mut request = String::new();
                if reader.read_line(&mut request).is_err() {
                    continue;
                }
                let path = request.split_whitespace().nth(1).unwrap_or("/").to_string();
                let mut if_none_match = None;
                let mut line = String::new();
                while reader.read_line(&mut line).is_ok() {
                    if line == "\r\n" || line == "\n" || line.is_empty() {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':') {
                        if name.eq_ignore_ascii_case("if-none-match") {
                            if_none_match = Some(value.trim().to_string());
                        }
                    }
                    line.clear();
                }
                let mut stream = reader.into_inner();
                let routes = routes.lock().expect("routes");
                let response = match routes.get(&path) {
                    None => {
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_vec()
                    }
                    Some(route) if route.etag.is_some() && if_none_match == route.etag => {
                        counted.lock().expect("hits").entry(path).or_default().1 += 1;
                        b"HTTP/1.1 304 Not Modified\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_vec()
                    }
                    Some(route) => {
                        counted.lock().expect("hits").entry(path).or_default().0 += 1;
                        let mut head = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n",
                            route.body.len()
                        );
                        if let Some(etag) = &route.etag {
                            head.push_str(&format!("ETag: {etag}\r\n"));
                        }
                        head.push_str("\r\n");
                        let mut bytes = head.into_bytes();
                        bytes.extend_from_slice(&route.body);
                        bytes
                    }
                };
                let _ = stream.write_all(&response);
                let _ = stream.flush();
            }
        });
        (format!("http://127.0.0.1:{port}"), hits)
    }

    /// A zip of `root`, every entry under `prefix/` when given.
    pub(crate) fn zip_tree(root: &Path, prefix: Option<&str>) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        let mut pending = vec![root.to_path_buf()];
        let mut files = Vec::new();
        while let Some(directory) = pending.pop() {
            for entry in fs::read_dir(&directory).expect("read").flatten() {
                if entry.file_type().expect("type").is_dir() {
                    pending.push(entry.path());
                } else {
                    files.push(entry.path());
                }
            }
        }
        files.sort();
        for file in files {
            let relative = file
                .strip_prefix(root)
                .expect("relative")
                .to_string_lossy()
                .replace('\\', "/");
            let name = match prefix {
                Some(prefix) => format!("{prefix}/{relative}"),
                None => relative,
            };
            writer.start_file(name, options).expect("start");
            writer
                .write_all(&fs::read(&file).expect("read"))
                .expect("write");
        }
        writer.finish().expect("finish").into_inner()
    }

    pub(crate) fn test_paths(root: &Path) -> SystemPaths {
        crate::state::tests::test_paths(root)
    }

    fn archive_route(routes: &Arc<Mutex<BTreeMap<String, Route>>>, path: &str, body: Vec<u8>) {
        routes
            .lock()
            .expect("routes")
            .insert(path.to_string(), Route { body, etag: None });
    }

    #[test]
    fn a_digest_mismatch_is_rejected_and_nothing_is_cached() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = test_paths(temp.path());
        let tree = temp.path().join("tree");
        write_package(&tree, "acme", "review", "review", None);
        let routes = Arc::new(Mutex::new(BTreeMap::new()));
        archive_route(&routes, "/a.zip", zip_tree(&tree, None));
        let (base, _) = serve(routes);
        let error = fetch_package(
            &paths,
            &base,
            "acme/review",
            "1.0.0",
            "/a.zip",
            &"0".repeat(64),
        )
        .expect_err("mismatch");
        assert!(error.contains("does not match"), "{error}");
        assert!(!package_root(&paths, "acme/review", "1.0.0")
            .expect("root")
            .exists());
    }

    #[test]
    fn a_zip_slip_entry_is_rejected() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = test_paths(temp.path());
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        writer
            .start_file("../escape.txt", zip::write::SimpleFileOptions::default())
            .expect("start");
        writer.write_all(b"escape").expect("write");
        let body = writer.finish().expect("finish").into_inner();
        let digest = crate::locator::sha256_hex(&body);
        let routes = Arc::new(Mutex::new(BTreeMap::new()));
        archive_route(&routes, "/slip.zip", body);
        let (base, _) = serve(routes);
        let error = fetch_package(&paths, &base, "acme/review", "1.0.0", "/slip.zip", &digest)
            .expect_err("zip slip");
        assert!(
            error.contains("unsafe") || error.contains("parent-directory"),
            "{error}"
        );
        assert!(!temp
            .path()
            .join("cache/agent-plugins/packages/acme/escape.txt")
            .exists());
    }

    #[test]
    fn a_single_root_folder_is_unwrapped_and_the_version_is_cached() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = test_paths(temp.path());
        let tree = temp.path().join("tree");
        write_package(&tree, "acme", "review", "review", None);
        let body = zip_tree(&tree, Some("review-1.0.0"));
        let digest = crate::locator::sha256_hex(&body);
        let routes = Arc::new(Mutex::new(BTreeMap::new()));
        archive_route(&routes, "/r.zip", body);
        let (base, hits) = serve(routes);
        let package = fetch_package(&paths, &base, "acme/review", "1.0.0", "/r.zip", &digest)
            .expect("package");
        assert!(package.root.join("agent-plugins.json").is_file());
        assert_eq!(package.item.id, "acme/review");
        assert_eq!(package.archive_digest, digest);
        // The second request is served from the immutable cache.
        fetch_package(&paths, &base, "acme/review", "1.0.0", "/r.zip", &digest).expect("cached");
        assert_eq!(hits.lock().expect("hits")["/r.zip"].0, 1);
    }

    #[test]
    fn an_unchanged_catalog_reuses_the_cache_after_a_304() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = test_paths(temp.path());
        let body = serde_json::json!({
            "generatedAt": "2026-12-05T00:00:00Z",
            "packages": [{
                "id": "acme/review", "namespace": "acme", "packageId": "review",
                "kind": "skill", "name": "Review", "description": "Reviews.",
                "version": "1.0.0", "archiveDigest": "0".repeat(64),
                "archiveUrl": "/api/v2/packages/acme/review/versions/1.0.0/archive",
                "tags": ["code"], "futureField": true
            }],
            "revoked": ["acme/old"]
        });
        let routes = Arc::new(Mutex::new(BTreeMap::new()));
        routes.lock().expect("routes").insert(
            "/api/v2/catalog".to_string(),
            Route {
                body: serde_json::to_vec(&body).expect("json"),
                etag: Some("\"v1\"".to_string()),
            },
        );
        let (base, hits) = serve(routes);
        let first = fetch_catalog(&paths, &base).expect("first");
        assert_eq!(first.packages[0].version, "1.0.0");
        assert_eq!(first.revoked, ["acme/old"]);
        let second = fetch_catalog(&paths, &base).expect("second");
        assert_eq!(second.packages[0].id, "acme/review");
        let hits = hits.lock().expect("hits");
        assert_eq!(hits["/api/v2/catalog"], (1, 1), "one 200, then one 304");
    }

    #[test]
    fn versions_and_ids_cannot_escape_the_cache() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = test_paths(temp.path());
        assert!(package_root(&paths, "acme/review", "../x").is_err());
        assert!(package_root(&paths, "../acme/review", "1.0.0").is_err());
        assert!(package_root(&paths, "acme/review", "1.2.0-beta.1").is_ok());
    }
}
