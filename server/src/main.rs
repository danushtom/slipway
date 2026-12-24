use std::{net::SocketAddr, sync::Arc};

use slipway::{app, config::Config, db::Db, live::Hub};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let config = Config::from_env();
    if !config.web_dir.join("index.html").exists() {
        tracing::warn!(
            "No web interface in {}. Build it with `npm run build` in the web folder.",
            config.web_dir.display()
        );
    }
    let db = Db::connect(&config.mongo_uri, &config.db_name)
        .await
        .map_err(|e| format!("Could not use MongoDB. Is it running as a replica set? {e}"))?;
    slipway::workflow::upgrade(&db)
        .await
        .map_err(|e| format!("Could not upgrade the database: {e:?}"))?;
    let cleaner = db.clone();
    tokio::spawn(async move {
        if let Err(error) = cleaner.clean_up().await {
            tracing::error!(?error, "clean-up will be tried again at the next start");
        }
    });
    let listener = tokio::net::TcpListener::bind(&config.addr)
        .await
        .map_err(|e| format!("Could not listen on {}: {e}", config.addr))?;
    tracing::info!("Slipway is listening on http://{}", listener.local_addr()?);

    let hub = Arc::new(Hub::default());
    let service = app(db, &config, hub.clone()).into_make_service_with_connect_info::<SocketAddr>();
    axum::serve(listener, service)
        .with_graceful_shutdown(async move {
            let _ = tokio::signal::ctrl_c().await;
            hub.close();
        })
        .await?;
    Ok(())
}
