mod access;
mod admin;
mod auth;
mod config;
mod db;
mod delivery;
mod error;
mod events;
mod facts;
mod host;
mod packages;
mod policy;
mod publish;
mod review;
mod seed;
mod storage;
mod taxonomy;

pub(crate) use auth::Identity;
pub use config::Config;
pub use error::{Error, Result};
pub use seed::seed_if_empty;
use std::{
    sync::{Arc, LazyLock},
    time::Duration,
};
pub use storage::copy::Summary as CopySummary;

#[derive(Clone)]
pub struct AppState {
    pub db: sqlx::PgPool,
    pub config: Arc<Config>,
    pub http: reqwest::Client,
    pub store: storage::Store,
    probes: Arc<host::Probes>,
    csp: axum::http::HeaderValue,
    limits: Arc<policy::Limits>,
    reviews: Arc<review::Reviews>,
    verifier: Arc<auth::Verifier>,
}
impl AppState {
    pub async fn new(config: Config) -> Result<Self> {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        if config.negotiate() && !cfg!(all(feature = "kerberos", target_os = "linux")) {
            return Err(Error::internal(
                "Negotiate requires the Linux kerberos feature.",
            ));
        }
        config.validate_directory()?;
        let verifier = Arc::new(auth::Verifier::new(&config)?);
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(60))
            .build()?;
        let db = sqlx::postgres::PgPoolOptions::new()
            .max_connections(20)
            .acquire_timeout(Duration::from_secs(5))
            .connect_with(config.database()?)
            .await?;
        if config.flag("Database__MigrateOnStartup", true) {
            db::migrate(&db).await?;
        }
        let config = Arc::new(config);
        let store = storage::Store::new(config.clone(), http.clone())?;
        if config.flag("Storage__CreateContainer", false) {
            store.create_container().await?;
        }
        tracing::info!(provider = store.provider(), location = %store.location(), "Archive store");
        Ok(Self {
            csp: host::content_policy(&config)?,
            probes: Arc::default(),
            limits: Arc::default(),
            reviews: Arc::default(),
            db,
            config,
            http,
            store,
            verifier,
        })
    }
}

/// `copy-archives`: copy every retained archive from the `from` store to the `to` store
/// (`Disk`, `ArtifactKeeper` or `Blob`, each configured as for the server). Dry run unless `apply`.
pub async fn copy_archives(
    config: Config,
    from: &str,
    to: &str,
    apply: bool,
) -> Result<CopySummary> {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(60))
        .build()?;
    let store = |provider: &str| {
        let mut config = config.clone();
        config.set("Storage__Provider", provider);
        config.set("Storage__CreateContainer", "");
        storage::Store::new(Arc::new(config), http.clone())
    };
    let (source, target) = (store(from)?, store(to)?);
    if source.provider() == target.provider() {
        return Err(Error::internal("Copy between two different stores."));
    }
    for (role, store) in [("source", &source), ("target", &target)] {
        tracing::info!(role, provider = store.provider(), location = %store.location(), "Archive store");
        if !store.healthy().await {
            return Err(Error::internal(format!(
                "The {role} store ({}) is not reachable.",
                store.provider()
            )));
        }
    }
    let db = sqlx::postgres::PgPoolOptions::new()
        .max_connections(2)
        .acquire_timeout(Duration::from_secs(5))
        .connect_with(config.database()?)
        .await?;
    storage::copy::copy_archives(&db, &source, &target, apply).await
}

pub async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    static SLOTS: LazyLock<Arc<tokio::sync::Semaphore>> =
        LazyLock::new(|| Arc::new(tokio::sync::Semaphore::new(4)));
    let permit = SLOTS
        .clone()
        .acquire_owned()
        .await
        .map_err(|_| Error::internal("Worker pool closed."))?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        work()
    })
    .await
    .map_err(|_| Error::internal("Worker failed."))?
}

pub fn router(state: AppState) -> axum::Router {
    use axum::{middleware::from_fn_with_state, routing::get, Router};
    let authenticated = auth::routes()
        .merge(access::routes())
        .merge(admin::routes())
        .merge(delivery::routes())
        .merge(events::routes())
        .merge(review::routes())
        .merge(publish::routes())
        .merge(taxonomy::routes())
        .route("/me", get(host::me))
        .route_layer(from_fn_with_state(state.clone(), policy::authorize));
    Router::new()
        .nest("/api/v2", authenticated)
        .merge(host::routes())
        .layer(from_fn_with_state(state.clone(), host::headers))
        .with_state(state)
}
#[cfg(test)]
mod integration;
#[cfg(test)]
mod test_support;
