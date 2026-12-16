//! Bucket behaviour with a hand-held clock: no sleeps, no flakes.

use std::time::{Duration, Instant};

use rate_limiter::bucket::{Bucket, Quota, Take};

fn quota() -> Quota {
    Quota { capacity: 3, refill_per_second: 2.0, max_in_flight: 10 }
}

#[test]
fn a_fresh_bucket_allows_a_full_burst_then_throttles() {
    let t0 = Instant::now();
    let q = quota();
    let mut b = Bucket::new(t0, &q);

    for i in 0..3 {
        match b.take(t0, &q) {
            Take::Allowed { remaining } => assert_eq!(remaining, 2 - i),
            other => panic!("expected allow on {i}, got {other:?}"),
        }
    }
    assert!(matches!(b.take(t0, &q), Take::Throttled { .. }));
}

#[test]
fn tokens_come_back_with_time() {
    let t0 = Instant::now();
    let q = Quota { capacity: 2, refill_per_second: 1.0, max_in_flight: 10 };
    let mut b = Bucket::new(t0, &q);

    assert!(matches!(b.take(t0, &q), Take::Allowed { .. }));
    assert!(matches!(b.take(t0, &q), Take::Allowed { .. }));
    assert!(matches!(b.take(t0, &q), Take::Throttled { .. }));

    // exactly one token per second
    let t1 = t0 + Duration::from_secs(1);
    assert!(matches!(b.take(t1, &q), Take::Allowed { .. }));
    assert!(matches!(b.take(t1, &q), Take::Throttled { .. }));
}

#[test]
fn throttled_tells_the_client_how_long_to_wait() {
    let t0 = Instant::now();
    let q = Quota { capacity: 1, refill_per_second: 4.0, max_in_flight: 10 };
    let mut b = Bucket::new(t0, &q);
    let _ = b.take(t0, &q);

    match b.take(t0, &q) {
        Take::Throttled { retry_after } => {
            assert!(retry_after >= Duration::from_millis(200));
            assert!(retry_after <= Duration::from_millis(300));
        }
        other => panic!("expected throttled, got {other:?}"),
    }
}

#[test]
fn in_flight_caps_concurrency_even_with_tokens_left() {
    let t0 = Instant::now();
    let q = Quota { capacity: 100, refill_per_second: 100.0, max_in_flight: 2 };
    let mut b = Bucket::new(t0, &q);

    assert!(matches!(b.take(t0, &q), Take::Allowed { .. }));
    assert!(matches!(b.take(t0, &q), Take::Allowed { .. }));
    assert_eq!(b.in_flight(), 2);
    assert!(matches!(b.take(t0, &q), Take::Busy { .. }));

    b.release();
    assert_eq!(b.in_flight(), 1);
    assert!(matches!(b.take(t0, &q), Take::Allowed { .. }));
}

#[test]
fn release_never_goes_below_zero() {
    let t0 = Instant::now();
    let q = quota();
    let mut b = Bucket::new(t0, &q);
    b.release();
    b.release();
    assert_eq!(b.in_flight(), 0);
}

#[test]
fn a_long_idle_gap_refills_to_capacity_and_no_further() {
    let t0 = Instant::now();
    let q = Quota { capacity: 5, refill_per_second: 10.0, max_in_flight: 10 };
    let mut b = Bucket::new(t0, &q);
    for _ in 0..5 {
        let _ = b.take(t0, &q);
    }
    b.refill(t0 + Duration::from_secs(3600), &q);
    assert_eq!(b.tokens(), 5.0);
}
