//! Go's `settings.EnvDuration` / `EnvInt`: `CHISEL_<NAME>` with a fallback.

use std::time::Duration;

use chisel_core::duration::parse_duration;

/// `CHISEL_<name>` as a Go duration (`1s`, `500ms`); `default` when unset or invalid.
pub fn duration(get: &dyn Fn(&str) -> Option<String>, name: &str, default: Duration) -> Duration {
    get(&format!("CHISEL_{name}"))
        .and_then(|v| parse_duration(&v).ok())
        .unwrap_or(default)
}

/// `CHISEL_<name>` as an integer; `default` when unset or invalid.
pub fn int(get: &dyn Fn(&str) -> Option<String>, name: &str, default: usize) -> usize {
    get(&format!("CHISEL_{name}"))
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &'static [(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        move |k| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| (*v).to_string())
        }
    }

    #[test]
    fn duration_reads_the_chisel_prefixed_go_duration() {
        let get = vars(&[("CHISEL_CONFIG_TIMEOUT", "1500ms")]);
        let d = duration(&get, "CONFIG_TIMEOUT", Duration::from_secs(10));
        assert_eq!(d, Duration::from_millis(1500));
    }

    #[test]
    fn duration_falls_back_when_unset_or_invalid() {
        let get = vars(&[("CHISEL_DIAL_TIMEOUT", "soon")]);
        let thirty = Duration::from_secs(30);
        assert_eq!(duration(&get, "DIAL_TIMEOUT", thirty), thirty);
        assert_eq!(duration(&get, "CONFIG_TIMEOUT", thirty), thirty);
    }

    #[test]
    fn int_reads_the_chisel_prefixed_integer() {
        let get = vars(&[("CHISEL_WS_BUFF_SIZE", "4096"), ("CHISEL_OTHER", "x")]);
        assert_eq!(int(&get, "WS_BUFF_SIZE", 0), 4096);
        assert_eq!(int(&get, "OTHER", 7), 7);
        assert_eq!(int(&get, "MISSING", 7), 7);
    }
}
