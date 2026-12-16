# rate-limiter

A per-key API rate limiter in Rust, built as one axum middleware. Two limits per key:
a **token bucket** for throughput and an **in-flight cap** for concurrency.

```bash
cargo run
curl -i -H 'x-api-key: demo' localhost:3000/slow
```

---

## What problem it solves

Two different failures look the same from the outside and are not the same thing:

- **Too fast** — a client sends 500 requests a second. The token bucket answers this: each key gets a steady refill, a burst of `capacity`, and a `Retry-After` when it runs dry.
- **Too much at once** — a client sends 8 requests that each take 2 seconds. There are tokens to spare, but the database behind them has 8 open connections and starts queueing. The in-flight cap answers this: a key may have `max_in_flight` requests executing at the same moment, and the ninth is refused with 429 until one finishes.

A limiter that only counts requests per second does not protect a slow upstream; it lets the same key open as many connections as it can send in a second. This one caps both.

---

## Architecture

![Architecture](docs/architecture.png)

Three bands: what arrives (request), what the process does with it, and what state it touches. A request crosses the router, `rate_limit` asks the `Limiter` for a decision, the `Limiter` takes from that key's `Bucket` inside the `DashMap`, and only an allowed request reaches a handler. `Drop` on the `Slot` guard is what gives the slot back. The sweeper trims buckets nobody is using.

| piece | crate | why this one |
|---|---|---|
| server | `axum 0.8` | router plus `middleware::from_fn` with typed state; no macro DSL to read |
| runtime | `tokio 1` | axum runs on it anyway; `TcpListener` and `interval` come from the same place |
| layer plumbing | `tower 0.5`, `tower-http 0.6` | the `Service` stack axum is built on; `TraceLayer` for request logs |
| bucket map | `dashmap 6` | sharded map: different keys never share a lock |
| serialisation | `serde 1`, `serde_json 1` | the 429 body only |
| errors | `thiserror 2` | declared, ready for typed errors when handlers need them |
| observability | `tracing 0.1`, `tracing-subscriber 0.3` | one structured log line per interesting event, env-filtered |

---

## Request lifecycle

```
incoming request
      │
      ▼
[key_for(req)] ─── x-api-key header → "key:demo"
      │            else peer IP        → "ip:1.2.3.4"
      │            else                → "anon"
      ▼
[limiter.try_acquire(key, Instant::now())]
      │
      ├── tokens ≥ 1  and  in_flight < max  → Allowed { remaining }
      │        tokens -= 1 ; in_flight += 1
      │
      ├── in_flight ≥ max                   → Busy      { retry_after }
      │
      └── tokens < 1                        → Throttled { retry_after }
              retry_after = (1 - tokens) / refill_per_second

      ▼
Allowed:
  → run the handler
  → add Ratelimit-Limit / -Remaining / -Reset headers
  → Slot guard drops → in_flight -= 1

Denied:
  → 429 with JSON body and Retry-After header
  → handler never runs
```

`Slot` is a struct whose only job is its `Drop` impl:

```rust
struct Slot { limiter: Limiter, key: String }
impl Drop for Slot {
    fn drop(&mut self) { self.limiter.release(&self.key); }
}
```

Because `Drop` runs on normal return, on `Err`, and while unwinding from a panic, the in-flight counter cannot leak. If you decrement by hand at the end of the handler, a panic leaves the slot held forever and that key is dead until restart.

---

## Sequence, one request

![Low-level design](docs/lld.png)

The order that matters: `try_acquire` happens **before** the handler, the `Slot` guard is created **only** when allowed, and `next.run(req)` sits between acquire and release. A rejected request never reaches the handler and never creates a guard.

---

## The bucket

Two numbers live in one struct:

| field | meaning |
|---|---|
| `tokens: f64` | burst budget, refilled with time |
| `last_refill: Instant` | when tokens were last topped up |
| `in_flight: u32` | requests from this key currently executing |

`take(now, quota)` is a pure function of the bucket and `now`:

1. `refill(now)` adds `elapsed_seconds × refill_per_second`, capped at `capacity`.
2. If `in_flight >= max_in_flight` → `Busy`.
3. If `tokens < 1.0` → `Throttled` with `retry_after = (1 - tokens) / refill_per_second`.
4. Otherwise `tokens -= 1`, `in_flight += 1`, `Allowed { remaining: floor(tokens) }`.

`now` is a parameter, not `Instant::now()` inside the function. That is why the tests do not sleep: they pass `t0 + Duration::from_secs(1)` and assert.

Tokens are `f64` on purpose. At 5 per second, half a second adds 2.5 tokens; integer division would lose the half and make the rate wrong at low quotas.

---

## Tokens over time

![Token bucket timeline](docs/bucket-timeline.png)

Six bursts inside a minute at capacity 5 and refill 1/s. The sawtooth is the bucket: a burst drains it, the flat slope is time refilling it, and the red lines are the requests that arrived with zero tokens left.

---

## The key

```rust
x-api-key header  → "key:<value>"
else peer IP      → "ip:<addr>"
else              → "anon"
```

`ConnectInfo<SocketAddr>` only exists when the server is started with `into_make_service_with_connect_info::<SocketAddr>()` — that call is in `main.rs`, and dropping it silently turns every anonymous caller into one shared `anon` bucket.

The key is a namespace, not an identity check. This layer does not authenticate; it limits a name and trusts whoever set it.

---

## Response headers

On a 200:

| header | value |
|---|---|
| `ratelimit-limit` | `capacity` |
| `ratelimit-remaining` | whole tokens left after this request |
| `ratelimit-reset` | tokens consumed so far (a counter, not a clock time) |

On a 429:

| header | value |
|---|---|
| `retry-after` | whole seconds, min 1 |
| `ratelimit-limit` | `capacity` |
| `ratelimit-remaining` | `0` |

Body:

```json
{ "error": "rate limit exceeded", "retry_after_ms": 240 }
```

`retry_after_ms` is exact; `retry-after` is rounded up for clients that only read the header.

---

## Project layout

```
src/
  bucket.rs        Bucket, Quota, Take — no I/O, no clock, no locks
  limiter.rs       Limiter — DashMap<key, Bucket>, try_acquire / release / sweep
  middleware.rs    rate_limit() — the axum from_fn layer, plus the Slot guard
  lib.rs           exposes the three modules so tests can use the crate
  main.rs          config, routes, sweeper task, TcpListener
tests/
  bucket.rs        six tests, all with a hand-held clock
```

`src/lib.rs` exists so `tests/bucket.rs` can `use rate_limiter::bucket::Bucket`. A binary-only crate cannot be imported by its own tests.

---

## Modules in order

**bucket.rs** — knows nothing about HTTP. Change the algorithm here and the layer does not care.

**limiter.rs** — owns the map. `try_acquire` gets or inserts a bucket under the key then takes from it. `sweep(now)` retains only buckets that are busy or recently touched, so an attacker using a million random API keys cannot grow memory without bound.

**middleware.rs** — translates HTTP to a `Decision` and back. This is the only place that knows about status codes and headers.

**main.rs** — the wiring. `Quota` is set here; routes are set here; the sweeper is spawned here.

---

## Configuration

```rust
Quota {
    capacity: 20,          // burst: requests that may arrive in the same instant
    refill_per_second: 5.0,// steady rate: one request every 200 ms
    max_in_flight: 8,      // requests from one key running at the same time
}
```

`idle_ttl: Duration::from_secs(600)` — a bucket with no running work that has not been touched for ten minutes is dropped by the sweeper. Tune it to the longest realistic gap between requests from a real client; too short and you lose the burst credit of an idle key, too long and the map grows.

---

## Tests

```bash
cargo test
```

Six tests, no sleeps, no HTTP:

| test | what it pins down |
|---|---|
| `a_fresh_bucket_allows_a_full_burst_then_throttles` | exactly `capacity` requests pass, the next is throttled |
| `tokens_come_back_with_time` | one token per second at rate 1.0, no more |
| `throttled_tells_the_client_how_long_to_wait` | `retry_after` is `(1 − tokens) / rate`, within a range |
| `in_flight_caps_concurrency_even_with_tokens_left` | a full concurrency slot refuses even with 100 tokens |
| `release_never_goes_below_zero` | double release cannot underflow the counter |
| `a_long_idle_gap_refills_to_capacity_and_no_further` | an hour of idle does not hand out more than `capacity` |

What the tests do not cover: the middleware itself, the header values, the sweeper. Those need a router-level test with `tower::ServiceExt::oneshot`, which is the next test to write.

---

## Design decisions and why

**DashMap over `Mutex<HashMap>`.** One lock serialises every request behind every other request, including different API keys. DashMap shards by hash, so different keys never contend and the same key only contends with itself — which is the contention you want when a client is being limited.

**`now` as a parameter.** Makes the refill arithmetic testable without `tokio::time::sleep`, which is slow and flaky under load.

**Two counters in one bucket.** Rate and concurrency are separate limits with separate failure modes; putting them in one struct keeps them under one lock and one key.

**`Busy` distinct from `Throttled`.** Same status code, different meaning. When you add metrics, the ratio between them tells you whether you need more capacity (throttled) or a faster upstream (busy).

**Per key, not per route.** Today `/echo` and `/slow` share a bucket. That is fine while the router has two toy routes; it becomes wrong the moment a cheap `/health` and an expensive `/search` are both limited by the same budget.

---

## Known limits

1. **One process, one map.** Two replicas each hand out `capacity`. Behind a load balancer a key gets twice the limit. The fix is Redis: same refill formula as a Lua script, key `ratelimit:{key}`, refill from the Redis server clock so replicas agree.
2. **No per-route buckets.** See above.
3. **No metrics.** Denials are logged via `tracing` but not counted; there is no Prometheus endpoint.
4. **`anon` bucket is shared.** Requests with no header and no `ConnectInfo` all share one key.

Roadmap order: per-route → router-level tests → metrics → Redis.

---

## Glossary

- **Token bucket** — a counter that refills at a fixed rate. Every request spends one token. Bursts pass until the counter is empty.
- **Burst** — how many requests may arrive back to back; equals `capacity`.
- **In flight** — a request currently executing, between `try_acquire` and the response.
- **Retry-After** — the header that tells a client how long to wait before retrying. Returning 429 without it makes clients hammer.
- **Sweeper** — a background task that drops idle buckets so memory is bounded.
- **Shard** — one of the internal locks inside DashMap; more shards, less contention.
