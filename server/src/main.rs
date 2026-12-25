use std::net::SocketAddr;

use slipway::{AppState, app, config::Config, db::Db, models::Purpose};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tracing_subscriber::EnvFilter;

/// Prints a link that sets a new password. For whoever runs the server, where it can't send
/// email: `slipway reset-password someone@example.com`.
async fn reset_password(state: &AppState) -> Result<(), Box<dyn std::error::Error>> {
    let email = std::env::args()
        .nth(2)
        .ok_or("Add the email address of the account.")?;
    let filter = mongodb::bson::doc! { "email": email.trim().to_lowercase() };
    let user = state
        .db
        .users()
        .find_one(filter)
        .await?
        .ok_or("There is no such account.")?;
    let link = slipway::mail::link(state, &user, Purpose::Reset).await;
    println!("{}", link.map_err(|e| format!("{e:?}"))?);
    Ok(())
}

/// Asks a server that is already running whether it is well. For container health checks,
/// so that the image needs no other tool for it.
async fn check(addr: &str) -> Result<(), Box<dyn std::error::Error>> {
    let port = addr.rsplit(':').next().unwrap_or("4000");
    let mut stream = tokio::net::TcpStream::connect(format!("127.0.0.1:{port}")).await?;
    let request = "GET /api/health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";
    stream.write_all(request.as_bytes()).await?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await?;
    if answer.starts_with("HTTP/1.1 200") {
        Ok(())
    } else {
        Err("not well".into())
    }
}

/// Waits for Ctrl+C, or for the signal that containers and services are stopped with.
async fn asked_to_stop() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = terminate.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let config = Config::from_env();
    if std::env::args().nth(1).as_deref() == Some("check") {
        return check(&config.addr).await;
    }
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
    let state = AppState::new(db, &config)?;
    if let Some("reset-password") = std::env::args().nth(1).as_deref() {
        return reset_password(&state).await;
    }
    let (cleaner, files) = (state.db.clone(), state.git.clone());
    tokio::spawn(async move {
        if let Err(error) = cleaner.clean_up(&files).await {
            tracing::error!(?error, "clean-up will be tried again at the next start");
        }
    });
    state.start_work();
    let listener = tokio::net::TcpListener::bind(&config.addr)
        .await
        .map_err(|e| format!("Could not listen on {}: {e}", config.addr))?;
    tracing::info!("Slipway is listening on http://{}", listener.local_addr()?);

    let hub = state.hub.clone();
    let service = app(state, &config).into_make_service_with_connect_info::<SocketAddr>();
    axum::serve(listener, service)
        .with_graceful_shutdown(async move {
            asked_to_stop().await;
            hub.close();
        })
        .await?;
    Ok(())
}
