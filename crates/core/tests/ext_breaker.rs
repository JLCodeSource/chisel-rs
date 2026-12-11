//! The circuit breaker of the extension API (decision 0016 §5): three panics in ten minutes.
#![cfg(feature = "ext")]

use std::time::{Duration, Instant};

use chisel_core::ext::Breaker;

#[test]
fn it_trips_on_the_third_panic_within_ten_minutes() {
    let breaker = Breaker::default();
    let start = Instant::now();
    assert!(!breaker.record(start));
    assert!(!breaker.record(start + Duration::from_secs(60)));
    assert!(breaker.record(start + Duration::from_secs(599)));
}

#[test]
fn a_panic_ten_minutes_old_no_longer_counts() {
    let breaker = Breaker::default();
    let start = Instant::now();
    assert!(!breaker.record(start));
    assert!(!breaker.record(start + Duration::from_secs(60)));
    assert!(!breaker.record(start + Duration::from_secs(600)));
    assert!(breaker.record(start + Duration::from_secs(601)));
}
