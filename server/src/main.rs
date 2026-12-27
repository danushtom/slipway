use std::net::SocketAddr;

use slipway::{
    AppState, app,
    auth::{digest, new_token},
    config::Config,
    db::Db,
    leaving, legal,
    models::{Purpose, Runner, User},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tracing_subscriber::EnvFilter;

/// The account whose email address was given after the command.
async fn named_account(state: &AppState) -> Result<User, Box<dyn std::error::Error>> {
    let email = std::env::args()
        .nth(2)
        .ok_or("Add the email address of the account.")?;
    let filter = mongodb::bson::doc! { "email": email.trim().to_lowercase() };
    let user = state.db.users().find_one(filter).await?;
    Ok(user.ok_or("There is no such account.")?)
}

/// Deletes an account or an organisation, for whoever runs the server: when someone asks for
/// it who can't sign in, or when the law or the terms demand it.
///   slipway delete-account someone@example.com --yes
///   slipway delete-organisation acme --yes
async fn delete(state: &AppState, what: &str) -> Result<(), Box<dyn std::error::Error>> {
    let sure = std::env::args().nth(3).as_deref() == Some("--yes");
    let done = if what == "delete-account" {
        let user = named_account(state).await?;
        println!("Account: {} <{}>", user.name, user.email);
        let all = leaving::consequences(&state.db, user.id).await;
        for org in all.map_err(|e| format!("{e:?}"))?.alone {
            println!(
                "With it goes the organisation {}, as nobody else is in it.",
                org.name
            );
        }
        match sure {
            true => leaving::delete_account(state, &user).await,
            false => return Err("This can't be undone. Add --yes to do it.".into()),
        }
    } else {
        let slug = std::env::args().nth(2).ok_or("Add its web address.")?;
        let filter = mongodb::bson::doc! { "slug": slug.to_lowercase() };
        let org = state.db.orgs().find_one(filter).await?;
        let org = org.ok_or("There is no such organisation.")?;
        let (people, projects) = (org.members.len(), org.project_count);
        println!(
            "Organisation: {}, people: {people}, projects: {projects}",
            org.name
        );
        match sure {
            true => leaving::remove_org(state, &org).await,
            false => return Err("This can't be undone. Add --yes to do it.".into()),
        }
    };
    done.map_err(|e| format!("{e:?}"))?.finish(state).await;
    // Time for the email about it to go out.
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    println!("Deleted.");
    Ok(())
}

/// Prints a link that sets a new password. For whoever runs the server, where it can't send
/// email: `slipway reset-password someone@example.com`.
async fn reset_password(state: &AppState) -> Result<(), Box<dyn std::error::Error>> {
    let user = named_account(state).await?;
    let link = slipway::mail::link(state, &user, Purpose::Reset).await;
    println!("{}", link.map_err(|e| format!("{e:?}"))?);
    Ok(())
}

/// The machines that do the pipelines of organisations without a runner of their own:
///   slipway build-machines
///   slipway add-build-machine berlin-1
///   slipway remove-build-machine berlin-1
/// Only here, because whoever has such a token gets to see code and secrets of every customer.
async fn build_machines(state: &AppState, what: &str) -> Result<(), Box<dyn std::error::Error>> {
    let runners = state.db.runners();
    if what == "build-machines" {
        let shared = mongodb::bson::doc! { "org_id": null };
        let mut all = runners.find(shared).sort(mongodb::bson::doc! { "name": 1 });
        all = all.limit(1000);
        let mut all = all.await?;
        let mut any = false;
        while all.advance().await? {
            let runner = all.deserialize_current()?;
            let seen = runner
                .seen_at
                .and_then(|at| at.try_to_rfc3339_string().ok());
            println!(
                "{}: {}, labels: {}",
                runner.name,
                seen.map_or("never connected".into(), |at| format!("last seen {at}")),
                runner.labels.join(", ")
            );
            any = true;
        }
        if !any {
            println!("There are none. Add one with: slipway add-build-machine some-name");
        }
        return Ok(());
    }
    let name = std::env::args()
        .nth(2)
        .ok_or("Add a name for the machine.")?;
    let named = mongodb::bson::doc! { "org_id": null, "name": &name };
    if what == "remove-build-machine" {
        return match runners.delete_many(named).await?.deleted_count {
            0 => Err("There is no such machine.".into()),
            _ => {
                println!("Removed. A job it is doing now fails within two minutes.");
                Ok(())
            }
        };
    }
    if name.is_empty() || name.len() > 60 {
        return Err("The name can have up to 60 characters.".into());
    }
    if runners.find_one(named).await?.is_some() {
        return Err("There is a machine with this name.".into());
    }
    let token = format!("{}{}", slipway::routes::runner::RUNNER_PREFIX, new_token());
    runners
        .insert_one(Runner {
            id: mongodb::bson::oid::ObjectId::new(),
            org_id: None,
            name,
            token: digest(&token),
            labels: vec![],
            version: String::new(),
            created_at: mongodb::bson::DateTime::now(),
            seen_at: None,
        })
        .await?;
    println!("SLIPWAY_RUNNER_TOKEN={token}");
    eprintln!("Copy it to the machine now: it is not shown again. See docs/DEPLOY.md.");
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
    legal::check(&config)?;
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
    match std::env::args().nth(1).as_deref() {
        Some("reset-password") => return reset_password(&state).await,
        Some(what @ ("delete-account" | "delete-organisation")) => {
            return delete(&state, what).await;
        }
        Some(what @ ("build-machines" | "add-build-machine" | "remove-build-machine")) => {
            return build_machines(&state, what).await;
        }
        _ => {}
    }
    if let Some(legal) = &state.legal {
        let kept = legal.keep(&state.db).await;
        kept.map_err(|e| format!("Could not store the terms: {e:?}"))?;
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
