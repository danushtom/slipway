use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use axum::{extract::ConnectInfo, http::Extensions};

use crate::error::{ApiError, ApiResult};

const WINDOW: Duration = Duration::from_secs(15 * 60);
/// Above this many entries, finished windows are cleared out.
const PRUNE_AT: usize = 10_000;

/// Counts attempts per key in fixed windows. It lives in memory, so the counts belong to
/// this one server process and start again when it restarts.
#[derive(Default)]
pub struct Limiter {
    windows: Mutex<HashMap<String, (u32, Instant)>>,
}

impl Limiter {
    /// Records an attempt, and refuses it once there have been more than `max` in the window.
    /// Counting before the work starts means parallel guesses cannot slip past the limit.
    pub fn hit(&self, key: &str, max: u32) -> ApiResult<()> {
        let now = Instant::now();
        let mut windows = self.windows.lock().unwrap_or_else(PoisonError::into_inner);
        if windows.len() > PRUNE_AT {
            windows.retain(|_, (_, start)| now.duration_since(*start) < WINDOW);
        }
        let window = windows.entry(key.to_owned()).or_insert((0, now));
        if now.duration_since(window.1) >= WINDOW {
            *window = (0, now);
        }
        window.0 = window.0.saturating_add(1);
        if window.0 > max {
            Err(ApiError::TooManyAttempts)
        } else {
            Ok(())
        }
    }

    pub fn clear(&self, key: &str) {
        self.windows
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(key);
    }
}

/// Where a request came from, as a limiter key. One IPv6 customer usually controls a whole
/// /64 block, so the block counts as a single source.
pub fn source(extensions: &Extensions) -> String {
    match extensions
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0.ip())
    {
        Some(IpAddr::V4(ip)) => ip.to_string(),
        Some(IpAddr::V6(ip)) => {
            let [a, b, c, d, ..] = ip.segments();
            format!("{a:x}:{b:x}:{c:x}:{d:x}")
        }
        None => "unknown".into(),
    }
}
