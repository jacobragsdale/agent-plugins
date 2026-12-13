use agent_plugins_server::{router, AppState, Config};

#[tokio::main(worker_threads = 4)]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let config = Config::from_env();
    let address = config
        .get("MARKETPLACE_LISTEN")
        .or_else(|| config.get("Kestrel__Endpoints__Http__Url"))
        .or_else(|| config.get("ASPNETCORE_URLS"))
        .unwrap_or("0.0.0.0:8080")
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .replace("*:", "0.0.0.0:");
    let app = AppState::new(config).await?;
    let db = app.db.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(300)).await;
            if let Err(error) = agent_plugins_server::discovery::cleanup_expired(&db).await {
                tracing::warn!(?error, "Could not remove expired discovery reviews");
            }
        }
    });
    let listener = tokio::net::TcpListener::bind(address).await?;
    tracing::info!(address=%listener.local_addr()?,"Marketplace ready");
    axum::serve(listener, router(app))
        .with_graceful_shutdown(shutdown())
        .await?;
    Ok(())
}
async fn shutdown() {
    #[cfg(unix)]
    if let Ok(mut terminate) =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
    {
        tokio::select! {_=terminate.recv()=>{},_=tokio::signal::ctrl_c()=>{}}
        return;
    }
    let _ = tokio::signal::ctrl_c().await;
}
