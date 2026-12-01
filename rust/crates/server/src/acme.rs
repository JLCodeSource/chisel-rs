//! `--tls-domain`: certificates from an ACME CA (LetsEncrypt), like Go's
//! `autocert.Manager` (`server/server_listen.go:25-87`).

use std::path::PathBuf;

/// LetsEncrypt's production directory, `autocert.DefaultACMEDirectory`.
pub const LETSENCRYPT_DIRECTORY: &str = "https://acme-v02.api.letsencrypt.org/directory";

/// The `$CHISEL_LE_*` settings (`settings.Env("LE_EMAIL")`, `settings.Env("LE_CACHE")`).
#[derive(Debug, PartialEq, Eq)]
pub struct Settings {
    /// `$CHISEL_LE_EMAIL`: the account's notification address.
    pub email: Option<String>,
    /// `$CHISEL_LE_CACHE` (`None` when disabled with `-`).
    pub cache: Option<PathBuf>,
    /// `$CHISEL_LE_DIRECTORY`: test-only ACME directory URL (Go has no such override).
    pub directory: String,
    /// `$CHISEL_LE_DIRECTORY_CA`: test-only PEM root trusted for the ACME server's TLS.
    pub directory_ca: Option<PathBuf>,
}

impl Settings {
    pub fn from_env(_get: &dyn Fn(&str) -> Option<String>) -> Self {
        unimplemented!()
    }
}

/// `server/server_listen.go:27-30`: domains and a key/cert pair are exclusive.
pub fn check_exclusive(
    _domains: &[String],
    _key: Option<&str>,
    _cert: Option<&str>,
) -> Result<(), String> {
    unimplemented!()
}

/// The suffix of the `Listening on` line when the port is not 443 (`server_listen.go:33-35`).
pub fn port_warning(_port: &str) -> &'static str {
    unimplemented!()
}

/// `autocert.HostWhitelist`: only the configured domains get a certificate.
pub fn check_host(_domains: &[String], _host: &str) -> Result<(), String> {
    unimplemented!()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &'static [(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        move |k| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| (*v).to_string())
        }
    }

    fn domains(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn cache_defaults_to_home_dot_cache_chisel() {
        let s = Settings::from_env(&env(&[("HOME", "/home/u")]));
        assert_eq!(s.cache, Some(PathBuf::from("/home/u/.cache/chisel")));
        assert_eq!(s.email, None);
        assert_eq!(s.directory, LETSENCRYPT_DIRECTORY);
        assert_eq!(s.directory_ca, None);
    }

    #[test]
    fn cache_env_overrides_and_dash_disables() {
        let s = Settings::from_env(&env(&[("HOME", "/h"), ("CHISEL_LE_CACHE", "/var/le")]));
        assert_eq!(s.cache, Some(PathBuf::from("/var/le")));
        let s = Settings::from_env(&env(&[("HOME", "/h"), ("CHISEL_LE_CACHE", "-")]));
        assert_eq!(s.cache, None);
    }

    #[test]
    fn email_and_test_directory_come_from_env() {
        let s = Settings::from_env(&env(&[
            ("CHISEL_LE_EMAIL", "ops@example.com"),
            ("CHISEL_LE_DIRECTORY", "https://localhost:14000/dir"),
            ("CHISEL_LE_DIRECTORY_CA", "/ca.pem"),
        ]));
        assert_eq!(s.email.as_deref(), Some("ops@example.com"));
        assert_eq!(s.directory, "https://localhost:14000/dir");
        assert_eq!(s.directory_ca, Some(PathBuf::from("/ca.pem")));
    }

    #[test]
    fn domains_with_key_and_cert_are_rejected() {
        let d = domains(&["a.example"]);
        assert_eq!(
            check_exclusive(&d, Some("k"), Some("c")),
            Err("cannot use key/cert and domains".to_string())
        );
    }

    #[test]
    fn domains_with_only_one_of_key_or_cert_are_allowed() {
        let d = domains(&["a.example"]);
        assert_eq!(check_exclusive(&d, Some("k"), None), Ok(()));
        assert_eq!(check_exclusive(&d, Some("k"), Some("")), Ok(()));
        assert_eq!(check_exclusive(&[], Some("k"), Some("c")), Ok(()));
    }

    #[test]
    fn only_port_443_skips_the_warning() {
        assert_eq!(port_warning("443"), "");
        assert_eq!(
            port_warning("8443"),
            " (WARNING: LetsEncrypt will attempt to connect to your domain on port 443)"
        );
    }

    #[test]
    fn host_whitelist_matches_case_insensitively() {
        let d = domains(&["one.example", "Two.Example"]);
        assert_eq!(check_host(&d, "ONE.example"), Ok(()));
        assert_eq!(check_host(&d, "two.example"), Ok(()));
        assert_eq!(
            check_host(&d, "evil.example"),
            Err("acme/autocert: host \"evil.example\" not configured in HostWhitelist".into())
        );
    }
}
