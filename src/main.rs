use std::{net::SocketAddr, sync::Arc};

use clap::Parser;
use contextguard::{config::Config, proxy::AppState};
use tokio::net::TcpListener;
use tracing::info;

#[derive(Debug, Parser)]
#[command(
    author,
    version,
    about = "Local reverse proxy for LLM context optimization"
)]
struct Cli {
    #[arg(long, env = "CONTEXTGUARD_BIND")]
    bind: Option<String>,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    init_tracing();

    let cli = Cli::parse();
    let config = Config::from_env(cli.bind)?;
    let bind_addr: SocketAddr = config.bind.parse()?;
    let state = Arc::new(AppState::new(config.clone()));
    let router = contextguard::proxy::router(state).into_make_service();

    info!(
        bind = %config.bind,
        default_provider = %config.default_provider,
        "starting ContextGuard"
    );

    let listener = TcpListener::bind(bind_addr).await?;
    axum::serve(listener, router).await?;
    Ok(())
}

fn init_tracing() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "info,contextguard=debug".into());

    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .json()
        .init();
}
