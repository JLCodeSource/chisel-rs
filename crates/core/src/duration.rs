//! Go-style durations.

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
    // Go keeps a duration in an int64 of nanoseconds and refuses more (about 292 years); so does
    // `from_secs_f64`, by panicking.
    if total >= i64::MAX as f64 / 1e9 {
        return Err(bad());
    }
    Ok(Duration::from_secs_f64(total))
}

/// Go's `settings.EnvDuration`: `CHISEL_<name>` from `get` as a Go duration (`1s`, `500ms`);
/// `default` when unset or invalid.
pub fn env_duration(
    get: &dyn Fn(&str) -> Option<String>,
    name: &str,
    default: Duration,
) -> Duration {
    get(&format!("CHISEL_{name}"))
        .and_then(|v| parse_duration(&v).ok())
        .unwrap_or(default)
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

#[cfg(test)]
mod tests {
    fn vars(pairs: &'static [(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        move |k| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| (*v).to_string())
        }
    }

    #[test]
    fn env_duration_reads_the_chisel_prefixed_go_duration() {
        let get = vars(&[("CHISEL_CONFIG_TIMEOUT", "1500ms")]);
        let d = env_duration(&get, "CONFIG_TIMEOUT", Duration::from_secs(10));
        assert_eq!(d, Duration::from_millis(1500));
    }

    #[test]
    fn env_duration_falls_back_when_unset_or_invalid() {
        let get = vars(&[("CHISEL_DIAL_TIMEOUT", "soon")]);
        let thirty = Duration::from_secs(30);
        assert_eq!(env_duration(&get, "DIAL_TIMEOUT", thirty), thirty);
        assert_eq!(env_duration(&get, "CONFIG_TIMEOUT", thirty), thirty);
    }

    use super::*;

    const MS: fn(u64) -> Duration = Duration::from_millis;

    #[test]
    fn formats_like_go() {
        assert_eq!(format_duration(MS(100)), "100ms");
        assert_eq!(format_duration(MS(1000)), "1s");
        assert_eq!(format_duration(MS(1500)), "1.5s");
        assert_eq!(format_duration(Duration::from_secs(300)), "5m0s");
        assert_eq!(format_duration(Duration::from_secs(90)), "1m30s");
    }

    /// Go's `time.ParseDuration` refuses what a `time.Duration` (an int64 of nanoseconds, about
    /// 292 years) cannot hold, with the same error as any other bad duration; it never panics.
    #[test]
    fn a_duration_too_large_for_go_is_invalid() {
        assert_eq!(
            parse_duration("9223372036s").unwrap(),
            Duration::from_secs(9_223_372_036)
        );
        for too_big in [
            "9223372037s",
            "2562048h",
            "31111111111111111111111111111111111111111111111110s",
            &"9".repeat(400),
        ] {
            assert_eq!(
                parse_duration(too_big),
                Err(format!("invalid duration {too_big:?}")),
                "{too_big}"
            );
        }
    }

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
}
