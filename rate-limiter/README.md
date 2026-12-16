# rate-limiter

A per-key API rate limiter in Rust: token bucket for throughput, a cap on in-flight requests for concurrency, both applied as one axum middleware.

## Run

```bash
cargo run
curl -i -H 'x-api-key: demo' localhost:3000/slow
```

## Structure

```
src/
  bucket.rs      Bucket: tokens + in_flight, pure logic, takes `now` as an argument
  limiter.rs     Limiter: DashMap<key, Bucket>, try_acquire / release / sweep
  middleware.rs  the axum layer: read key, acquire, run handler, release on drop
  main.rs        config, routes, sweeper task, server
tests/
  bucket.rs      six tests on the bucket with a hand-held clock
```

## How a request flows

```
request
  │
  ├─ key_for(req)         x-api-key → key:demo
  │                       else peer ip → ip:1.2.3.4
  │
  ├─ limiter.try_acquire(key, now)
  │     ├─ Tokens >= 1  and  in_flight < max  → Allowed   (tokens -= 1, in_flight += 1)
  │     ├─ Tokens <  1                        → Throttled (Retry-After = (1 - tokens) / rate)
  │     └─ in_flight >= max                   → Busy      (Retry-After = one token of time)
  │
  ├─ Allowed  → run handler → add Ratelimit-* headers → Slot drops → release
  └─ denied   → 429 JSON { error, retry_after_ms } + Retry-After header
```

The `Slot` guard is the important part: `in_flight` goes back down on return, on error, and on panic, because `Drop` runs in all three.

## Why DashMap

One `Mutex<HashMap>` would serialise every request behind one lock. DashMap shards by key hash, so different API keys never contend, and the same key only contends with itself — which is exactly the contention you want when someone is being rate limited.

## Why `now` is a parameter

`Bucket::take(now, quota)` never reads the clock itself. That makes the six tests deterministic: they pass `Instant::now() + Duration::from_secs(1)` instead of sleeping for a second.

## Tuning

`Quota` is one struct in `main.rs`:

```rust
Quota { capacity: 20, refill_per_second: 5.0, max_in_flight: 8 }
```

- `capacity` is the burst: how many requests can arrive in the same instant.
- `refill_per_second` is the steady rate.
- `max_in_flight` is the concurrency cap, separate from the rate. A slow upstream means requests stack up; this is the limit that protects it.

## What is not here yet

- Counting per route, not only per key. Today `/echo` and `/slow` share one bucket.
- A distributed bucket for more than one instance. The in-memory map is per process; across replicas you want Redis with the same refill maths as a Lua script.
- Metrics export. Sizes and denials are logged through `tracing` but not counted.

Those are the three next steps, in that order.
