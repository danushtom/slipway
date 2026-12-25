//! Webhooks: tells other programs about changes by calling an address of theirs. Like live
//! updates a call says what changed, not how; the rest can be fetched through the API.

use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use futures_util::TryStreamExt;
use hmac::{Hmac, Mac};
use mongodb::{
    bson::{DateTime, doc, to_document},
    options::ReturnDocument,
};
use reqwest::{
    Client, Url,
    dns::{Addrs, Name, Resolve, Resolving},
    redirect::Policy,
};
use serde_json::json;
use sha2::Sha256;
use tokio::sync::broadcast::error::RecvError;

use crate::{
    AppState,
    db::is_duplicate_key,
    error::{ApiError, ApiResult, bad},
    live::{Event, Signal},
    models::{Delivery, DeliveryStatus, Hook},
};

/// Minutes to wait after each failed try.
const WAITS: [i64; 5] = [1, 5, 30, 120, 600];
const LOOK_AGAIN: Duration = Duration::from_secs(15);

/// Whether an address belongs to the internet at large, and not to this computer or the
/// network it is in.
fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            !(ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_unspecified()
                || ip.is_broadcast()
                || ip.is_multicast()
                || ip.is_documentation()
                || a == 0
                || a >= 240
                || (a == 100 && (64..128).contains(&b))
                || (a == 192 && b == 0)
                || (a == 198 && (18..20).contains(&b)))
        }
        IpAddr::V6(ip) => match ip.to_ipv4_mapped() {
            Some(ip) => is_public(IpAddr::V4(ip)),
            None => {
                let first = ip.segments()[0];
                // Only 2000::/3 is handed out for the internet. Within it, 6to4 and Teredo
                // addresses can wrap a private one.
                (0x2000..0x4000).contains(&first)
                    && first != 0x2002
                    && !(first == 0x2001 && ip.segments()[1] == 0)
            }
        },
    }
}

/// Looks names up and leaves out private addresses. As the connection uses just these
/// results, a name cannot point somewhere else by the time it is called.
struct PublicOnly;

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found = tokio::net::lookup_host((name.as_str(), 0)).await?;
            let public: Vec<SocketAddr> = found.filter(|a| is_public(a.ip())).collect();
            if public.is_empty() {
                return Err("the address is not on the internet".into());
            }
            Ok(Box::new(public.into_iter()) as Addrs)
        })
    }
}

/// Makes the client that calls the addresses. They come from people, so it does not reach
/// into the server's own network unless the operator allows that.
pub fn client(allow_private: bool) -> Result<Client, String> {
    let builder = Client::builder()
        .timeout(Duration::from_secs(15))
        // A redirect could lead to a private address after all.
        .redirect(Policy::none())
        .no_proxy()
        .user_agent("Slipway");
    let builder = if allow_private {
        builder
    } else {
        builder.dns_resolver(Arc::new(PublicOnly))
    };
    builder.build().map_err(|e| e.to_string())
}

/// Checks an address someone entered.
pub fn check_url(url: &str, allow_private: bool) -> ApiResult<String> {
    let url = Url::parse(url.trim()).map_err(|_| bad("Enter a full address, with https://."))?;
    if !matches!(url.scheme(), "https" | "http") || url.as_str().len() > 1000 {
        return Err(bad("Enter an address that starts with https://."));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(bad("Leave the name and password out of the address."));
    }
    // Names are looked up when they are called. An address given as numbers never is.
    let host = url
        .host_str()
        .unwrap_or_default()
        .trim_matches(['[', ']'])
        .to_owned();
    let private = host.parse::<IpAddr>().is_ok_and(|ip| !is_public(ip)) || host == "localhost";
    if private && !allow_private {
        return Err(bad("That address is not on the internet."));
    }
    Ok(url.into())
}

/// Notes a delivery for every hook that wants to know about an event.
async fn note(state: &AppState, event: &Event) -> ApiResult<()> {
    let db = &state.db;
    let Some(project_id) = event.project_id else {
        return Ok(());
    };
    let topic = serde_json::to_value(event.topic).unwrap_or_default();
    let topic = topic.as_str().unwrap_or_default().to_owned();
    let filter = doc! { "project_id": project_id, "active": true, "events": &topic };
    let hooks: Vec<Hook> = db.hooks().find(filter).await?.try_collect().await?;
    if hooks.is_empty() {
        return Ok(());
    }
    let Some(project) = db.projects().find_one(doc! { "_id": project_id }).await? else {
        return Ok(());
    };
    let Some(org) = db.orgs().find_one(doc! { "_id": project.org_id }).await? else {
        return Ok(());
    };
    let body = json!({
        "event": topic,
        "number": event.number,
        "organisation": org.slug,
        "project": project.key,
        "at": super::routes::iso(DateTime::now()),
        "api": format!("{}/api/orgs/{}/projects/{}", state.mail.base, org.slug, project.key),
    });
    for hook in hooks {
        // Several servers hear about the same event. The id lets only one of them note it.
        let id = format!("{}:{}", hook.id, event.id);
        add(state, &hook, id, &topic, body.to_string()).await?;
    }
    state.hook_work.notify_one();
    Ok(())
}

pub async fn add(
    state: &AppState,
    hook: &Hook,
    id: String,
    event: &str,
    body: String,
) -> ApiResult<()> {
    let now = DateTime::now();
    let delivery = Delivery {
        id,
        hook_id: hook.id,
        project_id: hook.project_id,
        event: event.into(),
        body,
        status: DeliveryStatus::Waiting,
        tries: 0,
        next_at: now,
        answer: None,
        at: now,
    };
    match state.db.deliveries().insert_one(delivery).await {
        Err(error) if !is_duplicate_key(&error) => Err(error.into()),
        _ => Ok(()),
    }
}

/// Listens for events and notes what has to be delivered.
pub async fn listen(state: AppState) {
    loop {
        let Ok(mut signals) = state.hub.subscribe(&state.db).await else {
            tokio::time::sleep(LOOK_AGAIN).await;
            continue;
        };
        loop {
            match signals.recv().await {
                Ok(Signal::Event(event)) => {
                    if let Err(error) = note(&state, &event).await {
                        tracing::error!(?error, "could not note a webhook delivery");
                    }
                }
                Ok(Signal::Resync) | Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => break,
            }
        }
    }
}

/// Makes the calls that are due, one after another.
pub async fn deliver(state: AppState) {
    loop {
        match deliver_next(&state).await {
            Ok(true) => {}
            Ok(false) => tokio::select! {
                () = state.hook_work.notified() => {}
                () = tokio::time::sleep(LOOK_AGAIN) => {}
            },
            Err(error) => {
                tracing::error!(?error, "could not deliver webhooks");
                tokio::time::sleep(LOOK_AGAIN).await;
            }
        }
    }
}

/// Makes one call. Returns whether there was one to make.
pub async fn deliver_next(state: &AppState) -> ApiResult<bool> {
    let db = &state.db;
    let now = DateTime::now();
    let minutes = |n: i64| DateTime::from_millis(now.timestamp_millis() + n * 60_000);
    // Taken for two minutes, so that no other server calls at the same time, and yet
    // another try follows if this one is cut off.
    let taken = db
        .deliveries()
        .find_one_and_update(
            doc! { "status": "waiting", "next_at": { "$lte": now } },
            doc! { "$set": { "next_at": minutes(2) }, "$inc": { "tries": 1 } },
        )
        .sort(doc! { "next_at": 1 })
        .return_document(ReturnDocument::After)
        .await?;
    let Some(delivery) = taken else {
        return Ok(false);
    };
    let hook = db
        .hooks()
        .find_one(doc! { "_id": delivery.hook_id })
        .await?;
    let Some(hook) = hook else {
        db.deliveries()
            .delete_one(doc! { "_id": &delivery.id })
            .await?;
        return Ok(true);
    };
    let (good, answer) = call(state, &hook, &delivery).await?;
    let tries = usize::try_from(delivery.tries).unwrap_or(usize::MAX);
    let (status, next_at) = match (good, WAITS.get(tries.saturating_sub(1))) {
        (true, _) => ("sent", now),
        (false, Some(wait)) => ("waiting", minutes(*wait)),
        (false, None) => ("failed", now),
    };
    let set = doc! { "$set": { "status": status, "next_at": next_at, "answer": answer } };
    db.deliveries()
        .update_one(doc! { "_id": &delivery.id }, set)
        .await?;
    Ok(true)
}

async fn call(state: &AppState, hook: &Hook, delivery: &Delivery) -> ApiResult<(bool, String)> {
    let secret = state.vault.unlock(&hook.secret.bytes, &hook.id.to_hex())?;
    let mut signature = Hmac::<Sha256>::new_from_slice(secret.as_bytes())
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    signature.update(delivery.body.as_bytes());
    let signature = hex::encode(signature.finalize().into_bytes());
    let request = state
        .web
        .post(&hook.url)
        .header("content-type", "application/json")
        .header("x-slipway-event", &delivery.event)
        .header("x-slipway-delivery", &delivery.id)
        .header("x-slipway-signature", format!("sha256={signature}"))
        .body(delivery.body.clone());
    Ok(match request.send().await {
        Ok(response) => (
            response.status().is_success(),
            response.status().to_string(),
        ),
        Err(error) if error.is_timeout() => (false, "No answer within 15 seconds".into()),
        Err(error) => {
            // The innermost reason is the one that helps.
            let mut reason: &dyn std::error::Error = &error;
            while let Some(source) = reason.source() {
                reason = source;
            }
            (
                false,
                format!("Could not connect: {reason}")
                    .chars()
                    .take(300)
                    .collect(),
            )
        }
    })
}

/// Turns a hook into what is stored. Lives here so that all about its secret is in one file.
pub fn to_store(hook: &Hook) -> ApiResult<mongodb::bson::Document> {
    Ok(to_document(hook)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_addresses_are_recognised() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "192.168.1.1",
            "172.16.0.1",
            "169.254.169.254",
            "0.0.0.0",
            "100.64.0.1",
            "::1",
            "fe80::1",
            "fc00::1",
            "::ffff:127.0.0.1",
            "2002:7f00:1::",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["93.184.216.34", "2606:2800:220:1:248:1893:25c8:1946"] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn addresses_are_checked() {
        for url in [
            "ftp://example.com",
            "example.com",
            "http://127.0.0.1/x",
            "http://[::1]/",
            "http://localhost:80",
            "http://2130706433/",
            "http://0x7f.1/",
            "https://a:b@example.com",
        ] {
            assert!(check_url(url, false).is_err(), "{url}");
        }
        assert!(check_url("https://example.com/hook", false).is_ok());
        assert!(check_url("http://127.0.0.1:9000/x", true).is_ok());
    }
}
