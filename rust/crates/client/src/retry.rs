//! Reconnect policy: Go's `jpillora/backoff` timing and `connectionLoop` give-up rule.

use std::time::Duration;

/// Parses a Go `time.ParseDuration` string such as `1s`, `100ms`, `1.5m` or `1h30m`.
pub fn parse_duration(s: &str) -> Result<Duration, String> {
    let bad = || format!("invalid duration {s:?}");
    let mut rest = s.strip_prefix('+').unwrap_or(s);
    if rest == "0" {
        return Ok(Duration::ZERO);
    }
    if rest.is_empty() {
        return Err(bad());
    }
    let mut total = 0f64;
    while !rest.is_empty() {
        let num_end = rest
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .ok_or_else(bad)?;
        let n: f64 = rest[..num_end].parse().map_err(|_| bad())?;
        rest = &rest[num_end..];
        let unit_end = rest
            .find(|c: char| c.is_ascii_digit() || c == '.')
            .unwrap_or(rest.len());
        let secs = match &rest[..unit_end] {
            "ns" => 1e-9,
            "us" | "µs" | "μs" => 1e-6,
            "ms" => 1e-3,
            "s" => 1.0,
            "m" => 60.0,
            "h" => 3600.0,
            _ => return Err(bad()),
        };
        total += n * secs;
        rest = &rest[unit_end..];
    }
    Ok(Duration::from_secs_f64(total))
}

/// Formats like Go's `time.Duration.String` for the values a backoff produces (`100ms`, `1s`, `5m0s`).
pub fn format_duration(d: Duration) -> String {
    if d < Duration::from_secs(1) {
        return match d.as_nanos() {
            0 => "0s".into(),
            n if n < 1_000 => format!("{n}ns"),
            n if n < 1_000_000 => format!("{}µs", trim(n as f64 / 1e3)),
            n => format!("{}ms", trim(n as f64 / 1e6)),
        };
    }
    let secs = d.as_secs();
    let (h, m) = (secs / 3600, secs / 60 % 60);
    let s = trim((secs % 60) as f64 + f64::from(d.subsec_nanos()) / 1e9);
    match (h, m) {
        (0, 0) => format!("{s}s"),
        (0, _) => format!("{m}m{s}s"),
        _ => format!("{h}h{m}m{s}s"),
    }
}

fn trim(v: f64) -> String {
    let s = format!("{v:.9}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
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
    /// Go's defaults and clamping (client/client.go NewClient): a zero interval means 1s / 5m,
    /// and a maximum below the minimum is raised to it.
    pub fn from_flags(max_count: i64, min: &str, max: &str) -> Result<Self, String> {
        let or = |s: &str, default: Duration| -> Result<Duration, String> {
            let d = parse_duration(s).map_err(|e| format!("chisel client: {e}"))?;
            Ok(if d.is_zero() { default } else { d })
        };
        let min_interval = or(min, Duration::from_secs(1))?;
        let mut max_interval = or(max, Duration::from_secs(300))?;
        if max_interval < min_interval {
            crate::log::info!(
                "max-retry-interval ({}) raised to min-retry-interval ({})",
                format_duration(max_interval),
                format_duration(min_interval)
            );
            max_interval = min_interval;
        }
        Ok(Self {
            max_count,
            min_interval,
            max_interval,
        })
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
    fn parses_go_durations() {
        assert_eq!(parse_duration("100ms").unwrap(), MS(100));
        assert_eq!(parse_duration("1s").unwrap(), MS(1000));
        assert_eq!(parse_duration("5m").unwrap(), Duration::from_secs(300));
        assert_eq!(parse_duration("1h30m").unwrap(), Duration::from_secs(5400));
        assert_eq!(parse_duration("1.5s").unwrap(), MS(1500));
        assert_eq!(parse_duration("0").unwrap(), Duration::ZERO);
        for bad in ["", "s", "5", "5x", "ms5", "-1s"] {
            assert!(parse_duration(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn formats_like_go() {
        assert_eq!(format_duration(MS(100)), "100ms");
        assert_eq!(format_duration(MS(1000)), "1s");
        assert_eq!(format_duration(MS(1500)), "1.5s");
        assert_eq!(format_duration(Duration::from_secs(300)), "5m0s");
        assert_eq!(format_duration(Duration::from_secs(90)), "1m30s");
    }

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
        let r = Retry::from_flags(-1, "0s", "0s").unwrap();
        assert_eq!((r.min_interval, r.max_interval), (MS(1000), MS(300_000)));
        let r = Retry::from_flags(3, "2s", "500ms").unwrap();
        assert_eq!((r.min_interval, r.max_interval), (MS(2000), MS(2000)));
        assert!(Retry::from_flags(0, "soon", "5m").is_err());
        assert_eq!(r.max_label(), "3");
        assert_eq!(
            Retry::from_flags(-1, "1s", "5m").unwrap().max_label(),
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
