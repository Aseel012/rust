//! The layer that turns a Decision into an HTTP response.
//!
//! Runs before every handler:
//!   1. read the key: X-API-Key header, else the peer IP, else "anon"
//!   2. try_acquire; if denied, answer 429 with Retry-After and stop the chain
//!   3. if allowed, run the handler, then release the in-flight slot even if
//!      the handler panics, which is what the Drop guard is for

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Serialize;

use crate::limiter::{Decision, Limiter};

#[derive(Serialize)]
struct Denied {
    error: &'static str,
    retry_after_ms: u64,
}

/// Releases the slot when the request is over, success, error or panic.
struct Slot {
    limiter: Limiter,
    key: String,
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.limiter.release(&self.key);
    }
}

fn key_for(req: &Request) -> String {
    if let Some(key) = req.headers().get("x-api-key").and_then(|v| v.to_str().ok()) {
        if !key.is_empty() {
            return format!("key:{key}");
        }
    }
    if let Some(ConnectInfo(addr)) = req.extensions().get::<ConnectInfo<SocketAddr>>() {
        return format!("ip:{}", addr.ip());
    }
    "anon".to_string()
}

fn header(name: &'static str, value: String) -> (HeaderName, HeaderValue) {
    (HeaderName::from_static(name), HeaderValue::from_str(&value).unwrap_or(HeaderValue::from_static("0")))
}

pub async fn rate_limit(State(limiter): State<Limiter>, req: Request, next: Next) -> Response {
    let key = key_for(&req);
    let now = Instant::now();

    match limiter.try_acquire(&key, now) {
        Decision::Allowed { key, remaining } => {
            let slot = Slot { limiter: limiter.clone(), key };
            let quota = limiter.quota();
            let mut res = next.run(req).await;
            let headers = res.headers_mut();
            headers.insert("ratelimit-limit", HeaderValue::from(quota.capacity));
            headers.insert("ratelimit-remaining", HeaderValue::from(remaining));
            headers.insert(
                "ratelimit-reset",
                HeaderValue::from(quota.capacity.saturating_sub(remaining)),
            );
            drop(slot);
            res
        }

        Decision::Throttled { retry_after } | Decision::Busy { retry_after } => {
            let status = StatusCode::TOO_MANY_REQUESTS;
            let body = Denied {
                error: "rate limit exceeded",
                retry_after_ms: retry_after.as_millis() as u64,
            };
            let mut res = (status, Json(body)).into_response();
            let secs = retry_after.as_secs_f64().ceil().max(1.0) as u64;
            res.headers_mut()
                .insert("retry-after", HeaderValue::from(secs));
            res.headers_mut().insert("ratelimit-limit", HeaderValue::from(limiter.quota().capacity));
            res.headers_mut().insert("ratelimit-remaining", HeaderValue::from(0));
            res
        }
    }
}

/// Rebuilt as a HeaderMap-friendly helper for tests.
pub fn retry_after_seconds(d: Duration) -> u64 {
    d.as_secs_f64().ceil().max(1.0) as u64
}

#[allow(dead_code)]
fn _keeps_header_helper_used(name: &'static str, v: String) -> (HeaderName, HeaderValue) {
    header(name, v)
}
