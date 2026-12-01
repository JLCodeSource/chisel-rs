//! Go's `settings.EnvInt` (`EnvDuration` is `chisel_core::duration::env_duration`): `CHISEL_<NAME>` with a fallback.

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
    fn int_reads_the_chisel_prefixed_integer() {
        let get = vars(&[("CHISEL_WS_BUFF_SIZE", "4096"), ("CHISEL_OTHER", "x")]);
        assert_eq!(int(&get, "WS_BUFF_SIZE", 0), 4096);
        assert_eq!(int(&get, "OTHER", 7), 7);
        assert_eq!(int(&get, "MISSING", 7), 7);
    }
}
