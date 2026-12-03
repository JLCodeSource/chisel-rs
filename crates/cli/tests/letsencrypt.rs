//! `--tls-domain` against a local ACME server (Pebble), never the real LetsEncrypt.
//!
//! Gated: set `PEBBLE_BIN` to a Pebble binary
//! (`go install github.com/letsencrypt/pebble/v2/cmd/pebble@latest`) and `PEBBLE_CERTS` to
//! Pebble's `test/certs` directory (it holds `pebble.minica.pem` and `localhost/{cert,key}.pem`).
//! Without both the test skips, saying why. CI sets them (`.github/workflows/rust.yml`).

mod common;

use common::{StartError, free_port};
use std::ffi::OsStr;
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, SignatureScheme};
use rustls_pki_types::pem::PemObject;

/// Kills the child on drop so a failed assertion leaves nothing running.
struct Proc(Child);
impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn wait_for_port(port: u16) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(Instant::now() < deadline, "port {port} never opened");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[derive(Debug)]
struct AcceptAny;
impl ServerCertVerifier for AcceptAny {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }
    fn verify_tls13_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        rustls::crypto::aws_lc_rs::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// TLS handshake with `sni`; the served leaf certificate, or the handshake error.
fn leaf_for(port: u16, sni: &str) -> Result<Vec<u8>, String> {
    let config = ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AcceptAny))
        .with_no_client_auth();
    let name = ServerName::try_from(sni.to_string()).unwrap();
    let mut conn = rustls::ClientConnection::new(Arc::new(config), name).unwrap();
    let mut tcp = TcpStream::connect(("127.0.0.1", port)).map_err(|e| e.to_string())?;
    tcp.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    while conn.is_handshaking() {
        conn.complete_io(&mut tcp).map_err(|e| e.to_string())?;
    }
    let leaf = conn.peer_certificates().unwrap()[0].as_ref().to_vec();
    conn.send_close_notify();
    let _ = conn.complete_io(&mut tcp);
    Ok(leaf)
}

fn pebble_config(dir: &Path, certs: &Path, listen: u16, mgmt: u16, tls_port: u16) -> PathBuf {
    let config = format!(
        r#"{{"pebble":{{"listenAddress":"127.0.0.1:{listen}","managementListenAddress":"127.0.0.1:{mgmt}",
"certificate":"{c}/localhost/cert.pem","privateKey":"{c}/localhost/key.pem",
"httpPort":{http},"tlsPort":{tls_port},"ocspResponderURL":"","externalAccountBindingRequired":false}}}}"#,
        c = certs.display(),
        http = free_port(),
    );
    let path = dir.join("pebble.json");
    std::fs::write(&path, config).unwrap();
    path
}

struct Chisel {
    _proc: Proc,
    log: PathBuf,
}

/// Starts Pebble with its directory on `listen`; ready once Pebble serves on that port.
fn start_pebble(
    bin: &OsStr,
    dir: &Path,
    certs: &Path,
    [listen, mgmt, tls_port]: [u16; 3],
) -> Result<Proc, StartError> {
    let config = pebble_config(dir, certs, listen, mgmt, tls_port);
    let pebble = Proc(
        Command::new(bin)
            .arg("-config")
            .arg(&config)
            .env("PEBBLE_VA_NOSLEEP", "1")
            .env("PEBBLE_WFE_NONCEREJECT", "0")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("run pebble"),
    );
    wait_for_port(listen);
    Ok(pebble)
}

fn start_chisel(
    dir: &Path,
    port: u16,
    directory: &str,
    ca: &Path,
    tag: &str,
) -> Result<Chisel, StartError> {
    let log = dir.join(format!("{tag}.log"));
    let file = std::fs::File::create(&log).unwrap();
    let proc = Command::new(env!("CARGO_BIN_EXE_chisel"))
        .args([
            "server",
            "--port",
            &port.to_string(),
            "--tls-domain",
            "localhost",
        ])
        .env("HOME", dir)
        .env("CHISEL_LE_CACHE", dir.join("cache"))
        .env("CHISEL_LE_DIRECTORY", directory)
        .env("CHISEL_LE_DIRECTORY_CA", ca)
        .stdout(Stdio::null())
        .stderr(file)
        .spawn()
        .expect("run chisel");
    wait_for_port(port);
    Ok(Chisel {
        _proc: Proc(proc),
        log,
    })
}

fn read_log(c: &Chisel) -> String {
    std::fs::read_to_string(&c.log).unwrap()
}

#[test]
fn tls_domain_obtains_a_certificate_from_the_acme_server_and_caches_it() {
    let (Some(bin), Some(certs)) = (
        std::env::var_os("PEBBLE_BIN"),
        std::env::var_os("PEBBLE_CERTS"),
    ) else {
        eprintln!("SKIP: set PEBBLE_BIN and PEBBLE_CERTS to run the ACME test against Pebble");
        return;
    };
    let certs = PathBuf::from(certs);
    let dir = std::env::temp_dir().join(format!("chisel-le-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let (listen, mgmt, port) = (free_port(), free_port(), free_port());
    let _pebble = start_pebble(&bin, &dir, &certs, [listen, mgmt, port]).unwrap();
    let directory = format!("https://localhost:{listen}/dir");
    let ca = certs.join("pebble.minica.pem");

    // First start: nothing cached, so the handshake triggers an ACME order (tls-alpn-01).
    let first = start_chisel(&dir, port, &directory, &ca, "first").unwrap();
    let leaf = leaf_for(port, "localhost").expect("handshake after ordering");
    let log = read_log(&first);
    assert!(
        log.contains(&format!(
            "LetsEncrypt cache directory {}",
            dir.join("cache").display()
        )),
        "{log}"
    );
    assert!(
        log.contains("Accepting LetsEncrypt TOS and fetching certificate..."),
        "{log}"
    );
    assert!(
        log.contains(&format!(
            "Listening on https://0.0.0.0:{port} (WARNING: LetsEncrypt will attempt to connect to your domain on port 443)"
        )),
        "{log}"
    );
    // The certificate is cached like autocert's DirCache: key and chain PEM in a file named for the host.
    let cached = std::fs::read(dir.join("cache").join("localhost")).expect("cache file");
    let cached_leaf = CertificateDer::pem_slice_iter(&cached)
        .next()
        .expect("a cached certificate")
        .unwrap();
    assert_eq!(cached_leaf.as_ref(), leaf.as_slice());
    assert!(dir.join("cache").join("acme_account+key").exists());

    // A name outside --tls-domain gets no certificate.
    assert!(leaf_for(port, "other.example").is_err());
    drop(first);

    // Restart with the ACME server unreachable: the cached certificate is served.
    let second = start_chisel(&dir, port, "https://localhost:1/dir", &ca, "second").unwrap();
    assert_eq!(leaf_for(port, "localhost").unwrap(), leaf);
    assert!(
        !read_log(&second).contains("Accepting LetsEncrypt TOS"),
        "no new account when cached"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A scratch directory for one test, removed first so a rerun starts clean.
fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("chisel-le-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The hazard (crs-y6w): readiness was a connect probe, which any listener on the port
/// satisfies, so a chisel that had died of EADDRINUSE was reported as up and the TLS handshake
/// then went to a stranger. Readiness must come from chisel itself.
#[test]
fn a_foreign_listener_on_the_port_is_not_mistaken_for_chisel() {
    let dir = scratch("decoy");
    let decoy = TcpListener::bind("0.0.0.0:0").unwrap();
    let port = decoy.local_addr().unwrap().port();
    let ca = dir.join("unused-ca.pem");
    match start_chisel(&dir, port, "https://localhost:1/dir", &ca, "decoy") {
        Err(StartError::AddrInUse(_)) => {}
        Err(other) => panic!("expected an address-in-use failure, got {other:?}"),
        Ok(_) => panic!("reported chisel on port {port}, which another listener owns"),
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The same hazard for Pebble: its log says "Listening on" before it binds, so only Pebble's
/// own TLS certificate on the port proves it is Pebble.
#[test]
fn a_foreign_listener_on_the_port_is_not_mistaken_for_pebble() {
    let (Some(bin), Some(certs)) = (
        std::env::var_os("PEBBLE_BIN"),
        std::env::var_os("PEBBLE_CERTS"),
    ) else {
        eprintln!("SKIP: set PEBBLE_BIN and PEBBLE_CERTS to run the Pebble readiness test");
        return;
    };
    let dir = scratch("pebble-decoy");
    let decoy = TcpListener::bind("127.0.0.1:0").unwrap();
    let listen = decoy.local_addr().unwrap().port();
    let ports = [listen, free_port(), free_port()];
    match start_pebble(&bin, &dir, Path::new(&certs), ports) {
        Err(StartError::AddrInUse(_)) => {}
        Err(other) => panic!("expected an address-in-use failure, got {other:?}"),
        Ok(_) => panic!("reported Pebble on port {listen}, which another listener owns"),
    }
    let _ = std::fs::remove_dir_all(&dir);
}
