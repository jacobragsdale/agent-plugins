use crate::{Config, Error, Result};
use agent_plugins_package::hash::sha256_hex;
use bytes::Bytes;
use futures_util::TryStreamExt;
use reqwest::{Client, Method, StatusCode};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::{fs, sync::Mutex};
use tokio_util::io::StreamReader;

mod blob;
pub mod copy;

const LIMIT: usize = 50 * 1024 * 1024;
#[derive(Clone)]
pub enum Store {
    Local(PathBuf),
    Remote(Arc<Keeper>),
    Blob(Arc<blob::Blob>),
}
pub struct Keeper {
    config: Arc<Config>,
    client: Client,
    token: Mutex<Option<(Instant, String)>>,
}

impl Store {
    /// `Storage__Provider` selects `Disk`, `ArtifactKeeper` or `Blob` explicitly. Without it,
    /// earlier deployments keep their behavior: `ArtifactKeeper__LocalPath` means disk, else Keeper.
    pub fn new(config: Arc<Config>, client: Client) -> Result<Self> {
        let provider = config.get("Storage__Provider").map(str::to_ascii_lowercase);
        if config.flag("Storage__CreateContainer", false) && !config.development {
            return Err(Error::internal(
                "Storage__CreateContainer is only for Development.",
            ));
        }
        let local = config
            .get("Storage__LocalPath")
            .or_else(|| config.get("ArtifactKeeper__LocalPath"));
        let keeper = |config| {
            Self::Remote(Arc::new(Keeper {
                config,
                client: client.clone(),
                token: Mutex::default(),
            }))
        };
        Ok(match provider.as_deref() {
            None => match config.get("ArtifactKeeper__LocalPath") {
                Some(path) => Self::Local(path.into()),
                None => keeper(config),
            },
            Some("disk") => Self::Local(
                local
                    .ok_or_else(|| Error::internal("Disk storage requires Storage__LocalPath."))?
                    .into(),
            ),
            Some("artifactkeeper") => keeper(config),
            Some("blob") => Self::Blob(Arc::new(blob::Blob::new(&config, client.clone())?)),
            Some(_) => {
                return Err(Error::internal(
                    "Storage__Provider must be Disk, ArtifactKeeper or Blob.",
                ))
            }
        })
    }
    /// The store's name in operator messages.
    pub fn provider(&self) -> &'static str {
        match self {
            Self::Local(_) => "local disk storage",
            Self::Remote(_) => "Artifact Keeper",
            Self::Blob(_) => "Azure Blob Storage",
        }
    }
    /// Where archives go, for the startup log. Never includes credentials.
    pub fn location(&self) -> String {
        match self {
            Self::Local(root) => root.display().to_string(),
            Self::Remote(k) => k.base(),
            Self::Blob(b) => b.location(),
        }
    }
    /// Development only (see `Storage__CreateContainer`): create the Blob container.
    pub async fn create_container(&self) -> Result<()> {
        match self {
            Self::Blob(b) => b.create_container().await,
            _ => Ok(()),
        }
    }
    pub async fn healthy(&self) -> bool {
        match self {
            Self::Local(root) => fs::create_dir_all(root).await.is_ok(),
            Self::Remote(k) => k.send(Method::GET, "", None).await.is_ok(),
            Self::Blob(b) => b.healthy().await,
        }
    }
    async fn reader(&self, path: &str) -> Result<Box<dyn AsyncRead + Unpin + Send>> {
        validate(path)?;
        match self {
            Self::Local(root) => {
                let file =
                    fs::File::open(root.join(path))
                        .await
                        .map_err(|err| match err.kind() {
                            std::io::ErrorKind::NotFound => Error::not_found("Artifact"),
                            _ => err.into(),
                        })?;
                Ok(Box::new(file))
            }
            Self::Remote(k) => {
                let response = k.send(Method::GET, path, None).await?;
                let stream = response.bytes_stream().map_err(std::io::Error::other);
                Ok(Box::new(StreamReader::new(stream)))
            }
            Self::Blob(b) => b.reader(path).await,
        }
    }

    pub async fn get(&self, path: &str) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        self.reader(path)
            .await?
            .take((LIMIT + 1) as u64)
            .read_to_end(&mut bytes)
            .await?;
        if bytes.len() > LIMIT {
            return Err(Error::internal("Stored archive exceeds limit."));
        }
        Ok(bytes)
    }

    // Verify the entire archive before returning HTTP 200. The anonymous file
    // holds no repository lock and is released even if the caller disconnects.
    pub async fn download(&self, path: &str, digest: &str) -> Result<(fs::File, u64)> {
        let mut input = self.reader(path).await?;
        let mut file = fs::File::from_std(crate::blocking(|| Ok(tempfile::tempfile()?)).await?);
        let mut sha = Sha256::new();
        let mut size = 0;
        let mut buf = vec![0; 64 * 1024];
        loop {
            let n = input.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            size += n;
            if size > LIMIT {
                return Err(Error::internal("Stored archive exceeds limit."));
            }
            sha.update(&buf[..n]);
            file.write_all(&buf[..n]).await?;
        }
        if !hex::encode(sha.finalize()).eq_ignore_ascii_case(digest) {
            return Err(Error::new(502, "Archive digest mismatch."));
        }
        file.rewind().await?;
        Ok((file, size as u64))
    }

    pub async fn put(&self, path: &str, data: Vec<u8>) -> Result<()> {
        validate(path)?;
        if data.len() > LIMIT {
            return Err(Error::new(413, "Archive exceeds 50 MiB."));
        }
        match self {
            Self::Local(root) => {
                let target = root.join(path);
                crate::blocking(move || {
                    use std::io::Write;
                    let dir = target
                        .parent()
                        .ok_or_else(|| Error::internal("Invalid artifact path"))?;
                    std::fs::create_dir_all(dir)?;
                    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
                    tmp.write_all(&data)?;
                    tmp.persist_noclobber(target)
                        .map_err(|err| match err.error.kind() {
                            std::io::ErrorKind::AlreadyExists => {
                                Error::conflict("Artifact already exists.")
                            }
                            _ => Error::from(err.error),
                        })?;
                    Ok(())
                })
                .await
            }
            Self::Remote(k) => {
                #[derive(Deserialize)]
                struct Receipt {
                    checksum_sha256: Option<String>,
                }
                let digest = sha256_hex(&data);
                let receipt: Receipt = k
                    .send(Method::PUT, path, Some(data.into()))
                    .await?
                    .json()
                    .await?;
                if receipt
                    .checksum_sha256
                    .is_some_and(|hash| !hash.eq_ignore_ascii_case(&digest))
                {
                    return Err(Error::internal("Stored archive checksum mismatch."));
                }
                Ok(())
            }
            Self::Blob(b) => b.put(path, data).await,
        }
    }
    pub async fn delete(&self, path: &str) -> Result<()> {
        validate(path)?;
        match self {
            Self::Local(root) => match fs::remove_file(root.join(path)).await {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                result => Ok(result?),
            },
            Self::Remote(k) => {
                k.send(Method::DELETE, path, None).await?;
                Ok(())
            }
            Self::Blob(b) => b.delete(path).await,
        }
    }
}

fn validate(path: &str) -> Result<()> {
    if path.contains(['\\', '?', '#', '%'])
        || path.split('/').any(|item| matches!(item, "" | "." | ".."))
    {
        Err(Error::internal("Invalid artifact path."))
    } else {
        Ok(())
    }
}

impl Keeper {
    fn base(&self) -> String {
        self.config
            .value("ArtifactKeeper__BaseUrl", "http://artifact-keeper:8080")
            .trim_end_matches('/')
            .to_owned()
    }
    async fn login(&self, rejected: Option<&str>) -> Result<String> {
        #[derive(Deserialize)]
        struct Login {
            access_token: String,
        }
        let mut cache = self.token.lock().await;
        if let Some((until, token)) = &*cache {
            if *until > Instant::now() && rejected != Some(token.as_str()) {
                return Ok(token.clone());
            }
        }
        let login: Login = self
            .client
            .post(format!("{}/api/v1/auth/login", self.base()))
            .json(&serde_json::json!({
                "username": self.config.get("ArtifactKeeper__Username"),
                "password": self.config.get("ArtifactKeeper__Password")
            }))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        *cache = Some((
            Instant::now() + Duration::from_secs(600),
            login.access_token.clone(),
        ));
        Ok(login.access_token)
    }
    async fn send(
        &self,
        method: Method,
        path: &str,
        data: Option<Bytes>,
    ) -> Result<reqwest::Response> {
        let mut url = format!(
            "{}/api/v1/repositories/{}",
            self.base(),
            self.config.value("ArtifactKeeper__Repository", "files")
        );
        if !path.is_empty() {
            let operation = if method == Method::GET {
                "download"
            } else {
                "artifacts"
            };
            let prefix = self
                .config
                .get("ArtifactKeeper__Prefix")
                .unwrap_or("marketplace")
                .trim_matches('/');
            url = format!(
                "{url}/{operation}/{}",
                format!("{prefix}/{path}").trim_start_matches('/')
            );
        }
        let mut rejected = None;
        let mut retried = false;
        loop {
            let token = self.login(rejected.as_deref()).await?;
            let mut request = self
                .client
                .request(method.clone(), &url)
                .bearer_auth(&token);
            if let Some(data) = data.as_ref() {
                request = request
                    .header("Content-Type", "application/zip")
                    .body(data.clone());
            }
            let result = request.send().await;
            if !retried
                && result
                    .as_ref()
                    .map_or(true, |r| r.status().is_server_error())
            {
                retried = true;
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
            let response = result?;
            match response.status() {
                StatusCode::UNAUTHORIZED if rejected.is_none() => rejected = Some(token),
                StatusCode::CONFLICT => return Err(Error::conflict("Artifact already exists.")),
                StatusCode::NOT_FOUND if method == Method::DELETE => return Ok(response),
                StatusCode::NOT_FOUND => return Err(Error::not_found("Artifact")),
                status if method == Method::DELETE && !status.is_success() => {
                    return Err(Error::new(502, "Artifact deletion failed."))
                }
                status if status.is_success() => return Ok(response),
                _ => return Err(Error::new(503, "Artifact Keeper is unavailable.")),
            }
        }
    }
}

#[cfg(test)]
mod contract;
#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        routing::{get, post},
        Json, Router,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test]
    async fn remote_download_retries_once_reuses_login_and_checks_the_digest() {
        let logins = Arc::new(AtomicUsize::new(0));
        let requests = Arc::new(AtomicUsize::new(0));
        let login_count = logins.clone();
        let downloads = requests.clone();
        let app = Router::new()
            .route(
                "/api/v1/auth/login",
                post(move || async move {
                    login_count.fetch_add(1, Ordering::Relaxed);
                    Json(serde_json::json!({"access_token":"test-only"}))
                }),
            )
            .route(
                "/api/v1/repositories/files",
                get(|| async { StatusCode::OK }),
            )
            .route(
                "/api/v1/repositories/files/download/marketplace/test.zip",
                get(move || {
                    let n = downloads.fetch_add(1, Ordering::Relaxed);
                    async move {
                        match n {
                            1 | 2 => (StatusCode::OK, "archive"),
                            _ => (StatusCode::SERVICE_UNAVAILABLE, ""),
                        }
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let config = Config::test(&[("ArtifactKeeper__BaseUrl", &url)]);
        let store = Store::new(
            Arc::new(config),
            Client::builder().no_proxy().build().unwrap(),
        )
        .unwrap();
        assert!(store.healthy().await);
        let (mut file, size) = store
            .download("test.zip", &sha256_hex(b"archive"))
            .await
            .unwrap();
        assert_eq!(size, 7);
        let mut data = String::new();
        file.read_to_string(&mut data).await.unwrap();
        assert_eq!(data, "archive");
        assert_eq!(
            store
                .download("test.zip", "wrong")
                .await
                .unwrap_err()
                .status,
            502
        );
        assert_eq!(store.get("test.zip").await.unwrap_err().status, 503);
        assert_eq!(requests.load(Ordering::Relaxed), 5);
        assert_eq!(logins.load(Ordering::Relaxed), 1);
        server.abort();
    }
}
