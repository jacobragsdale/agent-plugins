pub mod access;
mod admin;
pub mod auth;
mod config;
mod contract;
pub mod db;
mod delivery;
pub mod discovery;
mod error;
mod events;
mod facts;
mod host;
mod inbox;
mod notifications;
mod policy;
pub mod publish;
pub mod storage;
pub use auth::Identity;
pub use config::Config;
pub use error::{Error, Result};
use std::{
    sync::{Arc, LazyLock},
    time::Duration,
};

#[derive(Clone)]
pub struct AppState {
    pub db: sqlx::PgPool,
    pub config: Arc<Config>,
    pub http: reqwest::Client,
    pub store: storage::Store,
    probes: Arc<host::Probes>,
    csp: axum::http::HeaderValue,
    limits: Arc<policy::Limits>,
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
        let store = storage::Store::new(config.clone(), http.clone());
        Ok(Self {
            csp: host::content_policy(&config)?,
            probes: Arc::default(),
            limits: Arc::default(),
            db,
            config,
            http,
            store,
            verifier,
        })
    }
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
        .merge(delivery::routes())
        .merge(events::routes())
        .merge(admin::routes())
        .merge(inbox::routes())
        .merge(notifications::routes())
        .merge(publish::routes())
        .merge(discovery::routes())
        .route("/me", get(host::me))
        .route_layer(from_fn_with_state(state.clone(), policy::authorize));
    Router::new()
        .nest("/api/v2", authenticated)
        .merge(host::routes())
        .route(
            "/metrics",
            get(events::metrics).layer(tower_http::compression::CompressionLayer::new()),
        )
        .layer(from_fn_with_state(state.clone(), host::headers))
        .with_state(state)
}
#[cfg(test)]
mod integration;
#[cfg(test)]
mod test_support;
