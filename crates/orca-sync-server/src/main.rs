use orca_sync_server::config::ServerConfig;
use orca_sync_server::{build_app_state, build_router};
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = ServerConfig::from_env()?;
    let bind_addr = config.bind_addr.clone();
    let state = build_app_state(config)?;
    let router = build_router(state);

    let listener = TcpListener::bind(&bind_addr).await?;
    let local_addr = listener.local_addr()?;
    eprintln!("orca-sync-server listening on http://{local_addr} (store=sqlite, media=local, broker=memory)");

    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    Ok(())
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
    eprintln!("orca-sync-server shutting down");
}
