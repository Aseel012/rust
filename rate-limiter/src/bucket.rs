//! Token bucket, per key.
//!
//! One bucket holds two independent limits:
//!   - tokens: how many requests per second a key may make (refilled by time)
//!   - in_flight: how many requests that key may have running at once
//!
//! A request is allowed only when both have room. The bucket is plain data with
//! an explicit `now`, so the whole thing is testable without sleeping.

use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy)]
pub struct Quota {
    /// Burst size, the most tokens a bucket can hold.
    pub capacity: u32,
    /// Tokens added per second.
    pub refill_per_second: f64,
    /// How many requests the same key may have running at the same time.
    pub max_in_flight: u32,
}

impl Default for Quota {
    fn default() -> Self {
        Self {
            capacity: 20,
            refill_per_second: 5.0,
            max_in_flight: 8,
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum Take {
    Allowed { remaining: u32 },
    /// Out of tokens: wait this long before trying again.
    Throttled { retry_after: Duration },
    /// Tokens are fine, but the key already has too many requests running.
    Busy { retry_after: Duration },
}

#[derive(Debug)]
pub struct Bucket {
    tokens: f64,
    last_refill: Instant,
    in_flight: u32,
}

impl Bucket {
    pub fn new(now: Instant, quota: &Quota) -> Self {
        Self {
            tokens: quota.capacity as f64,
            last_refill: now,
            in_flight: 0,
        }
    }

    pub fn refill(&mut self, now: Instant, quota: &Quota) {
        let elapsed = now.saturating_duration_since(self.last_refill);
        if elapsed.is_zero() {
            return;
        }
        let added = elapsed.as_secs_f64() * quota.refill_per_second;
        self.tokens = (self.tokens + added).min(quota.capacity as f64);
        self.last_refill = now;
    }

    pub fn take(&mut self, now: Instant, quota: &Quota) -> Take {
        self.refill(now, quota);

        if self.in_flight >= quota.max_in_flight {
            // A slot frees when a running request finishes. Estimate one token
            // of time, capped, so the client gets a sensible Retry-After.
            let retry = Duration::from_millis(
                (1000.0 / quota.refill_per_second.max(1.0)) as u64,
            );
            return Take::Busy { retry_after: retry.max(Duration::from_millis(50)) };
        }

        if self.tokens < 1.0 {
            let need = 1.0 - self.tokens;
            let secs = need / quota.refill_per_second.max(0.000_001);
            return Take::Throttled {
                retry_after: Duration::from_secs_f64(secs),
            };
        }

        self.tokens -= 1.0;
        self.in_flight += 1;
        Take::Allowed {
            remaining: self.tokens.floor() as u32,
        }
    }

    pub fn release(&mut self) {
        self.in_flight = self.in_flight.saturating_sub(1);
    }

    pub fn in_flight(&self) -> u32 {
        self.in_flight
    }

    pub fn tokens(&self) -> f64 {
        self.tokens
    }

    /// True when the bucket is untouched and empty of running work, so the
    /// sweeper may drop it.
    pub fn idle_for(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.last_refill)
    }
}
