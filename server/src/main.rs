use agent_plugins_server::{router, AppState, Config};
use std::process::ExitCode;

const USAGE: &str = "\
Usage: marketplace                      serve the marketplace
       marketplace copy-archives --from <store> --to <store> [--apply]

copy-archives copies every retained package archive between stores (Disk,
ArtifactKeeper or Blob, each configured as for the server), verifying size and
SHA-256 against PostgreSQL at both ends. Without --apply it only reports what it
would copy. It never overwrites an archive. It removes purged archives from the
target only with --apply. It exits 1 unless every retained archive is verified
in the target.";

#[tokio::main(worker_threads = 4)]
async fn main() -> Result<ExitCode, Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = args.first().map(String::as_str);
    let log = tracing_subscriber::fmt().with_env_filter(
        tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
    );
    match command {
        Some("copy-archives") => {
            log.with_writer(std::io::stderr).init();
            return copy_archives(&args[1..]).await;
        }
        Some("help" | "--help" | "-h") => {
            println!("{USAGE}");
            return Ok(ExitCode::SUCCESS);
        }
        // Any other arguments are ignored, as before.
        _ => log.init(),
    }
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
    if let Err(error) = agent_plugins_server::seed_if_empty(&app).await {
        tracing::warn!(?error, "Could not seed development data");
    }
    let listener = tokio::net::TcpListener::bind(address).await?;
    tracing::info!(address=%listener.local_addr()?,"Marketplace ready");
    axum::serve(listener, router(app))
        .with_graceful_shutdown(shutdown())
        .await?;
    Ok(ExitCode::SUCCESS)
}

async fn copy_archives(args: &[String]) -> Result<ExitCode, Box<dyn std::error::Error>> {
    let (mut from, mut to, mut apply) = (None, None, false);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--from" => from = args.next(),
            "--to" => to = args.next(),
            "--apply" => apply = true,
            _ => {
                eprintln!("{USAGE}");
                return Ok(ExitCode::from(2));
            }
        }
    }
    let (Some(from), Some(to)) = (from, to) else {
        eprintln!("{USAGE}");
        return Ok(ExitCode::from(2));
    };
    let summary = agent_plugins_server::copy_archives(Config::from_env(), from, to, apply).await?;
    let mode = if apply { "applied" } else { "dry run" };
    println!("{mode}: {summary}");
    Ok(if summary.clean() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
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
