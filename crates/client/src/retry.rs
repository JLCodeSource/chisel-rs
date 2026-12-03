//! Reconnect policy: Go's `jpillora/backoff` timing and `connectionLoop` give-up rule.

use std::time::Duration;

use chisel_core::duration::{format_duration, parse_duration};

/// A `--min-retry-interval` / `--max-retry-interval` value; the error is Go's flag-parse text.
pub fn parse_interval(value: &str) -> Result<Duration, String> {
    parse_duration(value).map_err(|e| format!("chisel client: {e}"))
}

/// The reconnect policy from `--max-retry-count`, `--min-retry-interval` and `--max-retry-interval`.
#[derive(Debug, Clone, Copy)]
pub struct Retry {
    /// Retries before giving up; negative is unlimited.
    pub max_count: i64,
    pub min_interval: Duration,
    pub max_interval: Duration,
}

impl Retry {
    /// Go's defaults and clamping (client/client.go:101-111, `NewClient`): a zero interval
    /// means 1s / 5m, and a maximum below the minimum is raised to it (and logged).
    pub fn new(max_count: i64, min: Duration, max: Duration) -> Self {
        let or = |d: Duration, default: Duration| if d.is_zero() { default } else { d };
        let min_interval = or(min, Duration::from_secs(1));
        let mut max_interval = or(max, Duration::from_secs(300));
        if max_interval < min_interval {
            crate::log::info!(
                "max-retry-interval ({}) raised to min-retry-interval ({})",
                format_duration(max_interval),
                format_duration(min_interval)
            );
            max_interval = min_interval;
        }
        Self {
            max_count,
            min_interval,
            max_interval,
        }
    }

    /// The max in "Attempt: n/<max>" log lines.
    pub fn max_label(&self) -> String {
        match self.max_count {
            n if n < 0 => "unlimited".into(),
            n => n.to_string(),
        }
    }
}

/// `backoff.Backoff` with factor 2 and no jitter, as the Go client configures it.
#[derive(Debug, Clone)]
pub struct Backoff {
    min: Duration,
    max: Duration,
    attempt: u32,
}

impl Backoff {
    pub fn new(min: Duration, max: Duration) -> Self {
        Self {
            min,
            max,
            attempt: 0,
        }
    }

    /// Retries counted since the last reset.
    pub fn attempt(&self) -> u32 {
        self.attempt
    }

    pub fn reset(&mut self) {
        self.attempt = 0;
    }

    /// The wait before the next retry, then counts the attempt.
    pub fn next_delay(&mut self) -> Duration {
        let d = if self.min >= self.max {
            self.max
        } else {
            let secs = self.min.as_secs_f64() * 2f64.powi(self.attempt.min(1000) as i32);
            Duration::try_from_secs_f64(secs)
                .unwrap_or(self.max)
                .clamp(self.min, self.max)
        };
        self.attempt += 1;
        d
    }
}

/// Whether `attempt` retries have used up `--max-retry-count` (negative is unlimited).
pub fn exhausted(attempt: u32, max_retry_count: i64) -> bool {
    max_retry_count >= 0 && i64::from(attempt) >= max_retry_count
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: fn(u64) -> Duration = Duration::from_millis;

    #[test]
    fn backoff_doubles_up_to_max_and_resets() {
        let mut b = Backoff::new(MS(100), MS(500));
        let got: Vec<_> = (0..5).map(|_| b.next_delay()).collect();
        assert_eq!(got, [MS(100), MS(200), MS(400), MS(500), MS(500)]);
        assert_eq!(b.attempt(), 5);
        b.reset();
        assert_eq!(b.next_delay(), MS(100));
    }

    #[test]
    fn backoff_survives_huge_attempt_counts() {
        let mut b = Backoff::new(MS(100), Duration::from_secs(300));
        for _ in 0..5000 {
            assert!(b.next_delay() <= Duration::from_secs(300));
        }
    }

    #[test]
    fn flags_default_and_clamp_like_go() {
        let r = Retry::new(
            -1,
            parse_interval("0s").unwrap(),
            parse_interval("0s").unwrap(),
        );
        assert_eq!((r.min_interval, r.max_interval), (MS(1000), MS(300_000)));
        let r = Retry::new(
            3,
            parse_interval("2s").unwrap(),
            parse_interval("500ms").unwrap(),
        );
        assert_eq!((r.min_interval, r.max_interval), (MS(2000), MS(2000)));
        assert!(parse_interval("soon").is_err());
        assert_eq!(r.max_label(), "3");
        assert_eq!(
            Retry::new(-1, MS(1000), MS(300_000)).max_label(),
            "unlimited"
        );
    }

    #[test]
    fn exhaustion_follows_max_retry_count() {
        assert!(exhausted(0, 0));
        assert!(!exhausted(1, 2));
        assert!(exhausted(2, 2));
        assert!(!exhausted(1_000_000, -1));
    }
}
