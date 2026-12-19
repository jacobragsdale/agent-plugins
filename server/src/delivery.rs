use crate::{access::View, blocking, AppState, Error, Identity, Result};
use agent_plugins_package::hash::sha256_hex;
use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, Method, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Extension, Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::{Cursor, Read};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/downloads/manifest", get(manifest))
        .route(
            "/packages/{ns}/{packageId}/versions/{version}/archive",
            get(download),
        )
        .route(
            "/packages/{ns}/{packageId}/versions/{version}/files",
            get(files),
        )
        .route(
            "/packages/{ns}/{packageId}/versions/{version}/files/{*path}",
            get(file),
        )
        .route(
            "/packages/{ns}/{packageId}/versions/{version}/file",
            get(portal_file),
        )
}

async fn manifest(State(s): State<AppState>) -> Json<Value> {
    let mut doc = json!({"schemaVersion":1,"release":null});
    if let Some(root) = s.config.get("Server__DownloadsPath") {
        if let Ok(bytes) = tokio::fs::read(std::path::Path::new(root).join("manifest.json")).await {
            if let Ok(mut parsed) = serde_json::from_slice::<Value>(&bytes) {
                doc["schemaVersion"] = json!(parsed["schemaVersion"].as_u64().unwrap_or(1).max(1));
                doc["release"] = parsed["release"].take();
            }
        }
    }
    Json(doc)
}

#[derive(Deserialize)]
struct Version {
    ns: String,
    #[serde(rename = "packageId")]
    id: String,
    version: String,
    path: Option<String>,
}
impl Version {
    async fn resolve(&self, s: &AppState, u: &Identity) -> Result<(String, String)> {
        View::load(s, u)
            .await?
            .readable(&self.ns, &self.id, &self.version)
            .await
    }
}
async fn verified(s: &AppState, path: &str, digest: &str) -> Result<Vec<u8>> {
    let bytes = s.store.get(path).await?;
    if !sha256_hex(&bytes).eq_ignore_ascii_case(digest) {
        return Err(Error::new(502, "Archive digest mismatch."));
    }
    Ok(bytes)
}

fn attachment(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || "-._ ".contains(ch) {
                ch
            } else {
                '_'
            }
        })
        .collect();
    format!("attachment; filename=\"{safe}\"")
}
fn cache(h: &HeaderMap, digest: &str, policy: &'static str) -> Result<(HeaderMap, bool)> {
    let etag = format!("\"{digest}\"");
    let matched = h
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|s| s.split(','))
        .map(str::trim)
        .any(|v| v == "*" || v.strip_prefix("W/").unwrap_or(v) == etag);
    let mut headers = HeaderMap::new();
    headers.insert(
        header::ETAG,
        etag.parse()
            .map_err(|_| Error::internal("Invalid validator."))?,
    );
    headers.insert(
        header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static(policy),
    );
    Ok((headers, matched))
}

async fn download(
    State(s): State<AppState>,
    Extension(u): Extension<Identity>,
    Path(v): Path<Version>,
    h: HeaderMap,
    method: Method,
) -> Result<Response> {
    let (path, digest) = v.resolve(&s, &u).await?;
    let (mut headers, matched) = cache(&h, &digest, "private, max-age=31536000, immutable")?;
    if matched {
        return Ok((StatusCode::NOT_MODIFIED, headers).into_response());
    }
    headers.insert(
        header::CONTENT_TYPE,
        "application/zip".parse().expect("static MIME type"),
    );
    let filename = attachment(&format!("{}-{}-{}.zip", v.ns, v.id, v.version));
    headers.insert(
        header::CONTENT_DISPOSITION,
        filename
            .parse()
            .map_err(|_| Error::internal("Invalid filename"))?,
    );
    if method == Method::HEAD {
        let size:i64=sqlx::query_scalar(r#"SELECT "SizeBytes" FROM "PackageVersions" WHERE "StoragePath"=$1 AND "ArchiveDigest"=$2 LIMIT 1"#).bind(path).bind(digest).fetch_one(&s.db).await?;
        headers.insert(header::CONTENT_LENGTH, size.into());
        return Ok(headers.into_response());
    }
    let (file, size) = s.store.download(&path, &digest).await?;
    headers.insert(header::CONTENT_LENGTH, size.into());
    let body = axum::body::Body::from_stream(tokio_util::io::ReaderStream::new(file));
    Ok((headers, body).into_response())
}

type Archive = zip::ZipArchive<Cursor<Vec<u8>>>;
fn open(bytes: Vec<u8>) -> Result<(Archive, String)> {
    let zip =
        Archive::new(Cursor::new(bytes)).map_err(|_| Error::internal("Unreadable archive."))?;
    let prefix = zip
        .file_names()
        .next()
        .and_then(|p| p.split_once('/'))
        .map(|(dir, _)| format!("{dir}/"))
        .filter(|prefix| zip.file_names().all(|n| n.starts_with(prefix)))
        .unwrap_or_default();
    Ok((zip, prefix))
}
async fn files(
    State(s): State<AppState>,
    Extension(u): Extension<Identity>,
    Path(v): Path<Version>,
) -> Result<Json<Vec<Value>>> {
    let (path, digest) = v.resolve(&s, &u).await?;
    let bytes = verified(&s, &path, &digest).await?;
    blocking(move || {
        let (mut zip, prefix) = open(bytes)?;
        let mut list = vec![];
        for index in 0..zip.len() {
            let entry = zip
                .by_index(index)
                .map_err(|_| Error::internal("Unreadable archive entry."))?;
            if entry.is_file() {
                list.push((entry.name()[prefix.len()..].to_owned(), entry.size()));
            }
        }
        list.sort();
        Ok(Json(
            list.into_iter()
                .map(|(path, size)| json!({"path":path,"size":size}))
                .collect(),
        ))
    })
    .await
}
#[derive(Deserialize)]
struct FileQuery {
    path: String,
}
async fn portal_file(
    State(s): State<AppState>,
    Extension(u): Extension<Identity>,
    Path(v): Path<Version>,
    Query(q): Query<FileQuery>,
    h: HeaderMap,
) -> Result<Response> {
    if q.path.trim().is_empty() {
        return Err(Error::invalid("Name the archive file path to read."));
    }
    let (path, digest) = v.resolve(&s, &u).await?;
    let tag = format!("{digest}:{}", &sha256_hex(q.path.as_bytes())[..16]);
    let (headers, matched) = cache(&h, &tag, "private, max-age=300")?;
    if matched {
        return Ok((StatusCode::NOT_MODIFIED, headers).into_response());
    }
    let bytes = verified(&s, &path, &digest).await?;
    Ok((headers, blocking(move || read(bytes, &q.path, true)).await?).into_response())
}
async fn file(
    State(s): State<AppState>,
    Extension(u): Extension<Identity>,
    Path(v): Path<Version>,
) -> Result<Response> {
    let (path, digest) = v.resolve(&s, &u).await?;
    let bytes = verified(&s, &path, &digest).await?;
    blocking(move || read(bytes, v.path.as_deref().unwrap_or_default(), false)).await
}
fn read(bytes: Vec<u8>, path: &str, portal: bool) -> Result<Response> {
    let (mut zip, prefix) = open(bytes)?;
    let entry = zip
        .by_name(&format!("{prefix}{path}"))
        .map_err(|_| Error::not_found(path))?;
    if !entry.is_file() {
        return Err(Error::not_found(path));
    }
    let mut data = Vec::new();
    let max = agent_plugins_package::sources::MAX_SOURCE_BYTES;
    entry.take(max + 1).read_to_end(&mut data)?;
    if data.len() as u64 > max {
        return Err(Error::new(413, "File exceeds source size limit."));
    }
    if portal && data.len() <= 5 * 1024 * 1024 {
        let mime = match std::path::Path::new(path)
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("png") => Some("image/png"),
            Some("jpg" | "jpeg") => Some("image/jpeg"),
            Some("gif") => Some("image/gif"),
            Some("webp") => Some("image/webp"),
            _ => None,
        };
        if let Some(mime) = mime {
            return Ok(([(header::CONTENT_TYPE, mime)], data).into_response());
        }
    }
    if data.len() <= 1024 * 1024 && !data.contains(&0) && std::str::from_utf8(&data).is_ok() {
        return Ok(([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], data).into_response());
    }
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_string()),
            (
                header::CONTENT_DISPOSITION,
                attachment(path.rsplit('/').next().unwrap_or_default()),
            ),
        ],
        data,
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut buf);
            for (name, bytes) in entries {
                zip.start_file(*name, SimpleFileOptions::default()).unwrap();
                zip.write_all(bytes).unwrap();
            }
            zip.finish().unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn extensionless_and_binary_files_use_safe_content_types() {
        let big = vec![b'a'; 1024 * 1024 + 1];
        let zip = make_zip(&[
            ("png", b"not an image"),
            (".png", b"dotfile"),
            ("dir.png/plain", b"hello"),
            ("assets/logo.png", b"\x89PNG\r\n\x1a\n"),
            ("assets/app.wasm", b"\x00asm\x01\x00\x00\x00"),
            ("large.json", &big),
        ]);

        for text_path in ["png", ".png", "dir.png/plain"] {
            let res = read(zip.clone(), text_path, true).unwrap();
            assert_eq!(
                res.headers().get(header::CONTENT_TYPE).unwrap(),
                "text/plain; charset=utf-8",
                "expected text/plain for {text_path}"
            );
        }

        let img = read(zip.clone(), "assets/logo.png", true).unwrap();
        assert_eq!(
            img.headers().get(header::CONTENT_TYPE).unwrap(),
            "image/png"
        );

        for attachment_path in ["assets/app.wasm", "large.json"] {
            let res = read(zip.clone(), attachment_path, true).unwrap();
            assert_eq!(
                res.headers().get(header::CONTENT_TYPE).unwrap(),
                "application/octet-stream",
                "expected octet-stream for {attachment_path}"
            );
            assert!(res
                .headers()
                .get(header::CONTENT_DISPOSITION)
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("attachment;"));
        }
    }
}
