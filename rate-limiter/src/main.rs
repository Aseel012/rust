//! HTTP surface. Two routes: a health check and a slow echo.
//!
//! Run:  cargo run
//! Try:  curl -i -H 'x-api-key: demo' localhost:3000/echo

use std::net::SocketAddr;
use std::time::Duration;

use axum::routing::{get, post};
use axum::{middleware as mw, Json, Router};
use serde_json::{json, Value};
use tower_http::trace::TraceLayer;

use rate_limiter::bucket::Quota;
use rate_limiter::limiter::Limiter;
use rate_limiter::middleware;

async fn health() -> Json<Value> {
    Json(json!({ "ok": true }))
}

/// Pretends to do work so the concurrency limit is visible: 120 ms per call.
async fn slow() -> Json<Value> {
    tokio::time::sleep(Duration::from_millis(120)).await;
    Json(json!({ "ok": true }))
}

pub fn app(limiter: Limiter) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/echo", post(slow))
        .route("/slow", get(slow))
        .layer(mw::from_fn_with_state(limiter.clone(), middleware::rate_limit))
        .layer(TraceLayer::new_for_http())
        .with_state(limiter)
}

/// Drops idle buckets every minute so the map cannot grow forever.
fn spawn_sweeper(limiter: Limiter) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(60));
        loop {
            tick.tick().await;
            let removed = limiter.sweep(std::time::Instant::now());
            if removed > 0 {
                tracing::debug!(removed, remaining = limiter.len(), "swept idle buckets");
            }
        }
    });
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "rate_limiter=debug,tower_http=info".into()),
        )
        .init();

    // 20 burst, 5 per second, 8 running at once, keys idle for 10 minutes are dropped
    let limiter = Limiter::new(
        Quota { capacity: 20, refill_per_second: 5.0, max_in_flight: 8 },
        Duration::from_secs(600),
    );

    spawn_sweeper(limiter.clone());

    let addr: SocketAddr = "0.0.0.0:3000".parse().unwrap();
    let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
    tracing::info!(%addr, "listening");
    axum::serve(
        listener,
        app(limiter).into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await
    .unwrap();
}
