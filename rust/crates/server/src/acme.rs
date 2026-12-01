//! `--tls-domain`: certificates from an ACME CA (LetsEncrypt), like Go's
//! `autocert.Manager` (`server/server_listen.go:25-87`).
//!
//! Like autocert this is lazy: nothing is ordered until a TLS client names a configured
//! domain (SNI). Domains are validated with `tls-alpn-01` on the listening port, which is
//! why LetsEncrypt needs it to be 443 (autocert answers `acme-tls/1` handshakes the same way).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use instant_acme::{
    Account, AuthorizationStatus, ChallengeType, Identifier, NewOrder, OrderStatus, RetryPolicy,
};
use rcgen::{CertificateParams, CustomExtension, KeyPair};
use tokio::net::TcpStream;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::crypto::aws_lc_rs::sign;
use tokio_rustls::rustls::pki_types::pem::PemObject;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tokio_rustls::rustls::server::Acceptor;
use tokio_rustls::rustls::sign::{CertifiedKey, SingleCertAndKey};
use tokio_rustls::{LazyConfigAcceptor, server::TlsStream};

use crate::log::info;

/// LetsEncrypt's production directory, `autocert.DefaultACMEDirectory`.
pub const LETSENCRYPT_DIRECTORY: &str = "https://acme-v02.api.letsencrypt.org/directory";

/// autocert renews a certificate this long before it expires (`renewBefore`).
const RENEW_BEFORE_SECS: i64 = 30 * 24 * 3600;
/// The ALPN protocol of a `tls-alpn-01` validation handshake (RFC 8737).
const ACME_TLS_ALPN: &[u8] = b"acme-tls/1";
/// autocert's `DirCache` key of the account's private key.
const ACCOUNT_KEY: &str = "acme_account+key";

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
    /// `user_home` is Go's `user.Current().HomeDir`, tried when `$HOME` is unset.
    pub fn from_env(
        get: &dyn Fn(&str) -> Option<String>,
        user_home: &dyn Fn() -> Option<String>,
    ) -> Self {
        let set = |name: &str| get(name).filter(|v| !v.is_empty());
        let cache = match set("CHISEL_LE_CACHE").as_deref() {
            Some("-") => None,
            Some(dir) => Some(PathBuf::from(dir)),
            None => {
                let home = set("HOME").or_else(user_home).unwrap_or_default();
                Some(Path::new(&home).join(".cache/chisel"))
            }
        };
        Settings {
            email: set("CHISEL_LE_EMAIL"),
            cache,
            directory: set("CHISEL_LE_DIRECTORY").unwrap_or_else(|| LETSENCRYPT_DIRECTORY.into()),
            directory_ca: set("CHISEL_LE_DIRECTORY_CA").map(PathBuf::from),
        }
    }
}

/// The home directory of `uid` in `passwd` (`/etc/passwd` format), like Go's `user.Current`.
fn home_from_passwd(passwd: &str, uid: u32) -> Option<String> {
    passwd.lines().find_map(|line| {
        // name:password:uid:gid:gecos:home:shell
        let f: Vec<&str> = line.split(':').collect();
        (f.len() >= 6 && f[2].parse() == Ok(uid)).then(|| f[5].to_string())
    })
}

/// The current user's home from the OS user database. Without `libc` (this crate has no
/// `unsafe`), the uid is the owner of `/proc/self`, so this finds nothing off Linux.
pub fn os_user_home() -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let uid = std::fs::metadata("/proc/self").ok()?.uid();
    home_from_passwd(&std::fs::read_to_string("/etc/passwd").ok()?, uid)
}

/// The account key as autocert stores it: a SEC1 `EC PRIVATE KEY` PEM.
fn account_key_to_pem(key: &KeyPair) -> Result<String, String> {
    Ok(key.serialize_pem())
}

/// Reads an account key written by autocert (SEC1) or by an earlier Rust build (PKCS#8).
fn account_key_from_pem(pem: &str) -> Option<KeyPair> {
    KeyPair::from_pem(pem).ok()
}

/// `server/server_listen.go:27-30`: domains and a key/cert pair are exclusive.
pub fn check_exclusive(
    domains: &[String],
    key: Option<&str>,
    cert: Option<&str>,
) -> Result<(), String> {
    let has_key_cert = key.is_some_and(|k| !k.is_empty()) && cert.is_some_and(|c| !c.is_empty());
    if !domains.is_empty() && has_key_cert {
        return Err("cannot use key/cert and domains".into());
    }
    Ok(())
}

/// The suffix of the `Listening on` line when the port is not 443 (`server_listen.go:33-35`).
pub fn port_warning(port: &str) -> &'static str {
    if port == "443" {
        ""
    } else {
        " (WARNING: LetsEncrypt will attempt to connect to your domain on port 443)"
    }
}

/// `autocert.HostWhitelist`: only the configured domains get a certificate.
pub fn check_host(domains: &[String], host: &str) -> Result<(), String> {
    if domains.iter().any(|d| d.eq_ignore_ascii_case(host)) {
        return Ok(());
    }
    Err(format!(
        "acme/autocert: host {host:?} not configured in HostWhitelist"
    ))
}

/// A certificate ready to serve, with its `notAfter` (unix seconds).
struct Issued {
    config: Arc<ServerConfig>,
    not_after: i64,
}

/// autocert's `Manager`: an on-demand certificate store for the configured domains.
pub struct Manager {
    domains: Vec<String>,
    settings: Settings,
    account: tokio::sync::OnceCell<Account>,
    /// Serialises ordering and cache reads so concurrent handshakes order a host once.
    ordering: tokio::sync::Mutex<()>,
    certs: Mutex<HashMap<String, Arc<Issued>>>,
    /// Pending `tls-alpn-01` challenge certificates by host.
    challenges: Mutex<HashMap<String, Arc<ServerConfig>>>,
}

impl Manager {
    /// Logs the cache directory like `tlsLetsEncrypt` (`server_listen.go:77-80`).
    pub fn new(domains: Vec<String>, settings: Settings) -> Self {
        if let Some(cache) = &settings.cache {
            info!("LetsEncrypt cache directory {}", cache.display());
        }
        Manager {
            domains,
            settings,
            account: tokio::sync::OnceCell::new(),
            ordering: tokio::sync::Mutex::new(()),
            certs: Mutex::default(),
            challenges: Mutex::default(),
        }
    }

    /// Reads the ClientHello, then answers a validation handshake (`None`: nothing more to
    /// serve) or finishes a normal one with the certificate for its SNI host
    /// (`Manager.GetCertificate`).
    pub async fn accept(&self, tcp: TcpStream) -> Result<Option<TlsStream<TcpStream>>, String> {
        let start = LazyConfigAcceptor::new(Acceptor::default(), tcp)
            .await
            .map_err(|e| e.to_string())?;
        let hello = start.client_hello();
        let host = hello
            .server_name()
            .map(str::to_ascii_lowercase)
            .ok_or("acme/autocert: missing server name")?;
        check_host(&self.domains, &host)?;
        let challenge = hello
            .alpn()
            .is_some_and(|mut protos| protos.any(|p| p == ACME_TLS_ALPN));
        if challenge {
            let config = lock(&self.challenges)
                .get(&host)
                .cloned()
                .ok_or_else(|| format!("acme/autocert: no token cert for {host:?}"))?;
            let mut stream = start.into_stream(config).await.map_err(|e| e.to_string())?;
            let _ = tokio::io::AsyncWriteExt::shutdown(&mut stream).await;
            return Ok(None);
        }
        let config = self.config_for(&host).await?;
        let stream = start.into_stream(config).await.map_err(|e| e.to_string())?;
        Ok(Some(stream))
    }

    /// The serving config of `host`: memory, then the cache, then a new order. A certificate
    /// within 30 days of expiry is renewed on the next handshake; if that fails the old one
    /// still serves until it expires.
    async fn config_for(&self, host: &str) -> Result<Arc<ServerConfig>, String> {
        if let Some(c) = self.fresh(host) {
            return Ok(c);
        }
        let _guard = self.ordering.lock().await;
        if let Some(c) = self.fresh(host) {
            return Ok(c);
        }
        let cached = self.load_cached(host);
        if let Some(c) = cached.as_ref().filter(|c| c.not_after > now()) {
            lock(&self.certs).insert(host.to_string(), c.clone());
        }
        if let Some(c) = cached
            .as_ref()
            .filter(|c| c.not_after - now() > RENEW_BEFORE_SECS)
        {
            return Ok(c.config.clone());
        }
        match self.order(host).await {
            Ok(issued) => Ok(issued.config.clone()),
            Err(e) => match cached.filter(|c| c.not_after > now()) {
                Some(c) => Ok(c.config.clone()),
                None => Err(e),
            },
        }
    }

    fn fresh(&self, host: &str) -> Option<Arc<ServerConfig>> {
        let certs = lock(&self.certs);
        let c = certs.get(host)?;
        (c.not_after - now() > RENEW_BEFORE_SECS).then(|| c.config.clone())
    }

    fn load_cached(&self, host: &str) -> Option<Arc<Issued>> {
        let pem = std::fs::read(self.settings.cache.as_ref()?.join(host)).ok()?;
        issued_from_pem(&pem).ok().map(Arc::new)
    }

    /// The ACME account: the cached key's account, else a new one (accepting the TOS).
    async fn account(&self) -> Result<&Account, String> {
        self.account
            .get_or_try_init(|| async {
                let cached = self
                    .read_cache(ACCOUNT_KEY)
                    .and_then(|pem| account_key_from_pem(&pem));
                let fresh = cached.is_none();
                let key = match cached {
                    Some(k) => k,
                    None => KeyPair::generate().map_err(|e| e.to_string())?,
                };
                if fresh {
                    info!("Accepting LetsEncrypt TOS and fetching certificate...");
                    self.write_cache(ACCOUNT_KEY, account_key_to_pem(&key)?.as_bytes())?;
                }
                let builder = match &self.settings.directory_ca {
                    Some(ca) => Account::builder_with_root(ca),
                    None => Account::builder(),
                }
                .map_err(|e| e.to_string())?;
                let signer = instant_acme::Key::from_pkcs8_der(key.serialized_der().into())
                    .map_err(|e| e.to_string())?;
                let (account, _) = builder
                    .create_from_key(
                        (
                            signer,
                            PrivateKeyDer::Pkcs8(key.serialized_der().to_vec().into()),
                        ),
                        self.settings.directory.clone(),
                    )
                    .await
                    .map_err(|e| format!("acme: {e}"))?;
                if let Some(email) = &self.settings.email {
                    let contact = format!("mailto:{email}");
                    account
                        .update_contacts(&[contact.as_str()])
                        .await
                        .map_err(|e| format!("acme: {e}"))?;
                }
                Ok(account)
            })
            .await
    }

    /// Orders a certificate for `host`, answering `tls-alpn-01` from `accept`.
    async fn order(&self, host: &str) -> Result<Arc<Issued>, String> {
        let acme = |e: instant_acme::Error| format!("acme: {e}");
        let account = self.account().await?;
        let identifiers = [Identifier::Dns(host.to_string())];
        let mut order = account
            .new_order(&NewOrder::new(&identifiers))
            .await
            .map_err(acme)?;
        let mut authorizations = order.authorizations();
        while let Some(authz) = authorizations.next().await {
            let mut authz = authz.map_err(acme)?;
            match authz.status {
                AuthorizationStatus::Pending => {}
                AuthorizationStatus::Valid => continue,
                other => return Err(format!("acme/autocert: authorization {other:?}")),
            }
            let mut challenge = authz
                .challenge(ChallengeType::TlsAlpn01)
                .ok_or("acme/autocert: no tls-alpn-01 challenge offered")?;
            let digest = challenge.key_authorization().digest();
            let config = challenge_config(host, digest.as_ref())?;
            lock(&self.challenges).insert(host.to_string(), config);
            challenge.set_ready().await.map_err(acme)?;
        }
        let outcome = self.finish_order(&mut order, host).await;
        lock(&self.challenges).remove(host);
        let (key_pem, chain_pem) = outcome?;
        let pem = format!("{key_pem}{chain_pem}");
        let issued = Arc::new(issued_from_pem(pem.as_bytes())?);
        self.write_cache(host, pem.as_bytes())?;
        lock(&self.certs).insert(host.to_string(), issued.clone());
        Ok(issued)
    }

    async fn finish_order(
        &self,
        order: &mut instant_acme::Order,
        host: &str,
    ) -> Result<(String, String), String> {
        let acme = |e: instant_acme::Error| format!("acme: {e}");
        let status = order
            .poll_ready(&RetryPolicy::default())
            .await
            .map_err(acme)?;
        if status != OrderStatus::Ready {
            return Err(format!("acme/autocert: order status {status:?}"));
        }
        let key = KeyPair::generate().map_err(|e| e.to_string())?;
        let csr = CertificateParams::new(vec![host.to_string()])
            .and_then(|p| p.serialize_request(&key))
            .map_err(|e| e.to_string())?;
        order.finalize_csr(csr.der()).await.map_err(acme)?;
        let chain = order
            .poll_certificate(&RetryPolicy::default())
            .await
            .map_err(acme)?;
        Ok((key.serialize_pem(), chain))
    }

    fn read_cache(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.settings.cache.as_ref()?.join(name)).ok()
    }

    /// autocert's `DirCache.Put`: the directory is created `0700`, files `0600`.
    fn write_cache(&self, name: &str, data: &[u8]) -> Result<(), String> {
        let Some(dir) = &self.settings.cache else {
            return Ok(());
        };
        let io = |e: std::io::Error| e.to_string();
        std::fs::create_dir_all(dir).map_err(io)?;
        let path = dir.join(name);
        std::fs::write(&path, data).map_err(io)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).map_err(io)?;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(io)?;
        }
        Ok(())
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// A cache entry (private key PEM, then the certificate chain PEM, like `DirCache`).
fn issued_from_pem(pem: &[u8]) -> Result<Issued, String> {
    let key = PrivateKeyDer::from_pem_slice(pem).map_err(|e| e.to_string())?;
    let chain = CertificateDer::pem_slice_iter(pem)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let leaf = chain
        .first()
        .ok_or("acme/autocert: no certificate in cache")?;
    let (_, parsed) = x509_parser::parse_x509_certificate(leaf).map_err(|e| e.to_string())?;
    let not_after = parsed.validity().not_after.timestamp();
    let config = ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(chain, key)
        .map_err(|e| format!("tls: {e}"))?;
    Ok(Issued {
        config: Arc::new(config),
        not_after,
    })
}

/// The self-signed certificate that answers `tls-alpn-01` (RFC 8737 §3): the host as its
/// only SAN and the `id-pe-acmeIdentifier` extension carrying the key authorization digest.
fn challenge_config(host: &str, digest: &[u8]) -> Result<Arc<ServerConfig>, String> {
    let e = |e: rcgen::Error| e.to_string();
    let mut params = CertificateParams::new(vec![host.to_string()]).map_err(e)?;
    params
        .custom_extensions
        .push(CustomExtension::new_acme_identifier(digest));
    let key = KeyPair::generate().map_err(e)?;
    let cert = params.self_signed(&key).map_err(e)?;
    // `with_single_cert` would reject this certificate: its critical acmeIdentifier extension
    // is one webpki does not know, so build the key unchecked.
    let signing_key =
        sign::any_supported_type(&PrivateKeyDer::Pkcs8(key.serialized_der().to_vec().into()))
            .map_err(|e| format!("tls: {e}"))?;
    let certified = CertifiedKey::new(vec![cert.der().clone()], signing_key);
    let mut config = ServerConfig::builder()
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(SingleCertAndKey::from(certified)));
    config.alpn_protocols = vec![ACME_TLS_ALPN.to_vec()];
    Ok(Arc::new(config))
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
        let s = Settings::from_env(&env(&[("HOME", "/home/u")]), &|| None);
        assert_eq!(s.cache, Some(PathBuf::from("/home/u/.cache/chisel")));
        assert_eq!(s.email, None);
        assert_eq!(s.directory, LETSENCRYPT_DIRECTORY);
        assert_eq!(s.directory_ca, None);
    }

    /// Go falls back to `user.Current().HomeDir` when `$HOME` is unset (`server_listen.go:60-66`).
    #[test]
    fn cache_falls_back_to_the_os_user_home_without_home() {
        let s = Settings::from_env(&env(&[]), &|| Some("/home/os".into()));
        assert_eq!(s.cache, Some(PathBuf::from("/home/os/.cache/chisel")));
        let s = Settings::from_env(&env(&[("HOME", "")]), &|| Some("/home/os".into()));
        assert_eq!(s.cache, Some(PathBuf::from("/home/os/.cache/chisel")));
        let s = Settings::from_env(&env(&[("HOME", "/h")]), &|| Some("/home/os".into()));
        assert_eq!(s.cache, Some(PathBuf::from("/h/.cache/chisel")));
        // With no user either, Go joins onto "".
        let s = Settings::from_env(&env(&[]), &|| None);
        assert_eq!(s.cache, Some(PathBuf::from(".cache/chisel")));
    }

    /// A key written by Go's `x509.MarshalECPrivateKey` + `pem.Encode` (autocert's account key).
    const GO_ACCOUNT_KEY: &str = "-----BEGIN EC PRIVATE KEY-----
MHcCAQEEIFx4g2PJNgszRF6cA6eVh/85YNnKt1DPNLVf6CjzcgdjoAoGCCqGSM49
AwEHoUQDQgAERTKi72IsUeWF7I5uEFq5LxvVQFfo1mr5VxYwnLd5j7ZkKfYfPU3e
+UllFmfP7GSuLToLbedkwr37iZO4EPKTVA==
-----END EC PRIVATE KEY-----
";

    #[test]
    fn reads_an_account_key_written_by_go_and_writes_it_back_identically() {
        let key = account_key_from_pem(GO_ACCOUNT_KEY).expect("Go's SEC1 key must load");
        assert_eq!(account_key_to_pem(&key).unwrap(), GO_ACCOUNT_KEY);
    }

    #[test]
    fn new_account_keys_are_written_as_sec1_and_read_back() {
        let key = KeyPair::generate().unwrap();
        let pem = account_key_to_pem(&key).unwrap();
        assert!(pem.starts_with("-----BEGIN EC PRIVATE KEY-----\n"), "{pem}");
        let back = account_key_from_pem(&pem).unwrap();
        assert_eq!(back.public_key_raw(), key.public_key_raw());
    }

    #[test]
    fn reads_the_pkcs8_account_key_of_an_earlier_build() {
        let key = KeyPair::generate().unwrap();
        let back = account_key_from_pem(&key.serialize_pem()).unwrap();
        assert_eq!(back.public_key_raw(), key.public_key_raw());
    }

    #[test]
    fn passwd_lookup_finds_the_uid_home() {
        let passwd = "root:x:0:0:root:/root:/bin/bash\n# c\nbob:x:1000:1000:Bob,,,:/home/bob:/bin/zsh\nbad line\n";
        assert_eq!(home_from_passwd(passwd, 1000).as_deref(), Some("/home/bob"));
        assert_eq!(home_from_passwd(passwd, 0).as_deref(), Some("/root"));
        assert_eq!(home_from_passwd(passwd, 7), None);
    }

    #[test]
    fn cache_env_overrides_and_dash_disables() {
        let s = Settings::from_env(&env(&[("HOME", "/h"), ("CHISEL_LE_CACHE", "/var/le")]), &|| None);
        assert_eq!(s.cache, Some(PathBuf::from("/var/le")));
        let s = Settings::from_env(&env(&[("HOME", "/h"), ("CHISEL_LE_CACHE", "-")]), &|| None);
        assert_eq!(s.cache, None);
    }

    #[test]
    fn email_and_test_directory_come_from_env() {
        let s = Settings::from_env(
            &env(&[
                ("CHISEL_LE_EMAIL", "ops@example.com"),
                ("CHISEL_LE_DIRECTORY", "https://localhost:14000/dir"),
                ("CHISEL_LE_DIRECTORY_CA", "/ca.pem"),
            ]),
            &|| None,
        );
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
