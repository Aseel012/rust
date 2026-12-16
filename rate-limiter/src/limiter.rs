//! The shared state: one DashMap of buckets, keyed by API key or IP.
//!
//! DashMap shards internally, so different keys do not contend. A key's bucket
//! is created on first sight and dropped by the sweeper after it has been idle.

use std::sync::Arc;
use std::time::{Duration, Instant};

use dashmap::DashMap;

use crate::bucket::{Bucket, Quota, Take};

#[derive(Clone)]
pub struct Limiter {
    inner: Arc<Inner>,
}

struct Inner {
    buckets: DashMap<String, Bucket>,
    quota: Quota,
    idle_ttl: Duration,
}

impl Limiter {
    pub fn new(quota: Quota, idle_ttl: Duration) -> Self {
        Self {
            inner: Arc::new(Inner {
                buckets: DashMap::new(),
                quota,
                idle_ttl,
            }),
        }
    }

    pub fn quota(&self) -> Quota {
        self.inner.quota
    }

    /// Try to start a request for `key` at `now`.
    pub fn try_acquire(&self, key: &str, now: Instant) -> Decision {
        let mut entry = self
            .inner
            .buckets
            .entry(key.to_string())
            .or_insert_with(|| Bucket::new(now, &self.inner.quota));

        match entry.take(now, &self.inner.quota) {
            Take::Allowed { remaining } => Decision::Allowed {
                key: key.to_string(),
                remaining,
            },
            Take::Throttled { retry_after } => Decision::Throttled { retry_after },
            Take::Busy { retry_after } => Decision::Busy { retry_after },
        }
    }

    pub fn release(&self, key: &str) {
        if let Some(mut bucket) = self.inner.buckets.get_mut(key) {
            bucket.release();
        }
    }

    /// Drop buckets with no running work that have been idle longer than the TTL.
    pub fn sweep(&self, now: Instant) -> usize {
        let before = self.inner.buckets.len();
        self.inner
            .buckets
            .retain(|_, bucket| bucket.in_flight() > 0 || bucket.idle_for(now) < self.inner.idle_ttl);
        before - self.inner.buckets.len()
    }

    pub fn len(&self) -> usize {
        self.inner.buckets.len()
    }

    pub fn in_flight(&self, key: &str) -> u32 {
        self.inner
            .buckets
            .get(key)
            .map(|bucket| bucket.in_flight())
            .unwrap_or(0)
    }
}

#[derive(Debug)]
pub enum Decision {
    Allowed { key: String, remaining: u32 },
    Throttled { retry_after: Duration },
    Busy { retry_after: Duration },
}
