//! Drives `chisel_core::keys` from fixtures/keys.json (generated from Go).

use chisel_core::keys::{PrivateKey, determ_rand, generate_key_file, server_key};
use serde_json::Value;

fn fixture() -> Value {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/keys.json");
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(v["schema"], "chisel-rs/keys/v1");
    v
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

#[test]
fn every_vector_matches_go_byte_for_byte() {
    let f = fixture();
    let vectors = f["vectors"].as_array().unwrap();
    assert!(vectors.len() >= 12);
    for v in vectors {
        let name = v["name"].as_str().unwrap();
        let seed = unhex(v["seed_hex"].as_str().unwrap());
        let want_rand = v["determ_rand_hex"].as_str().unwrap();
        assert_eq!(
            hex(&determ_rand(&seed, want_rand.len() / 2)),
            want_rand,
            "{name}: determ_rand"
        );
        let k = PrivateKey::from_seed(&seed);
        let s = |key: &str| v[key].as_str().unwrap().to_string();
        assert_eq!(
            hex(&k.scalar_bytes()),
            s("private_scalar_hex"),
            "{name}: scalar"
        );
        assert_eq!(
            hex(&k.public_point()),
            s("public_point_hex"),
            "{name}: point"
        );
        assert_eq!(k.pem(), s("pem"), "{name}: pem");
        assert_eq!(k.chisel_key(), s("chisel_key"), "{name}: chisel_key");
        assert_eq!(k.public_key(), s("public_key"), "{name}: public_key");
        assert_eq!(k.fingerprint(), s("fingerprint"), "{name}: fingerprint");
    }
}

fn cli_cases(mode: &str) -> Vec<Value> {
    fixture()["cli"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["mode"] == mode)
        .cloned()
        .collect()
}

/// A case's scratch directory, removed with the guard.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let d = std::env::temp_dir().join(format!("chisel-keys-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Scratch(d)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn expand(s: &str, dir: &std::path::Path) -> String {
    s.replace("{dir}", dir.to_str().unwrap())
}

fn case_args(case: &Value, dir: &std::path::Path) -> Vec<String> {
    case["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| expand(a.as_str().unwrap(), dir))
        .collect()
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .map(|i| args[i + 1].clone())
}

#[test]
fn server_cases_resolve_the_expected_key_or_error() {
    for case in cli_cases("server") {
        let name = case["name"].as_str().unwrap();
        let scratch = Scratch::new(name);
        let dir = scratch.path();
        for (f, content) in case["files"].as_object().into_iter().flatten() {
            std::fs::write(dir.join(f), content.as_str().unwrap()).unwrap();
        }
        let args = case_args(&case, dir);
        let env: std::collections::HashMap<String, String> = case["env"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| (k.clone(), expand(v.as_str().unwrap(), dir)))
            .collect();
        let lookup = |k: &str| env.get(k).cloned();
        let got = server_key(
            flag(&args, "--keyfile").as_deref(),
            flag(&args, "--key").as_deref(),
            &lookup,
        );
        let expect = &case["expect"];
        if let Some(fp) = expect["fingerprint"].as_str() {
            let key = got.unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(key.fingerprint(), fp, "{name}");
            // Only P-256 keys sign through HostKey; russh signs the others (an RSA
            // signature depends on the negotiated hash).
            let p256 = key.ssh_key().algorithm()
                == russh::keys::Algorithm::Ecdsa {
                    curve: russh::keys::EcdsaCurve::NistP256,
                };
            assert_eq!(key.sign(b"exchange hash").is_some(), p256, "{name}");
        } else if let Some(pat) = expect["fingerprint_pattern"].as_str() {
            assert_eq!(pat, "^[A-Za-z0-9+/]{43}=$", "{name}: update this test");
            let fp = got.unwrap().fingerprint();
            assert!(fp.len() == 44 && fp.ends_with('='), "{name}: {fp}");
        } else {
            let want = expect["error_contains"].as_str().unwrap();
            let err = got
                .err()
                .unwrap_or_else(|| panic!("{name}: expected error"));
            assert!(err.contains(want), "{name}: {err:?} lacks {want:?}");
        }
    }
}

#[test]
fn keygen_cases_write_the_expected_key() {
    for case in cli_cases("keygen") {
        let name = case["name"].as_str().unwrap();
        let scratch = Scratch::new(name);
        let dir = scratch.path();
        let args = case_args(&case, dir);
        let mut out = Vec::new();
        // CHISEL_KEY is deliberately not consulted by keygen.
        generate_key_file(
            &flag(&args, "--keygen").unwrap(),
            &flag(&args, "--key").unwrap_or_default(),
            &mut out,
        )
        .unwrap();
        let out = String::from_utf8(out).unwrap();
        let expect = &case["expect"];
        if let Some(want) = expect["stdout"].as_str() {
            assert_eq!(out, want, "{name}");
        }
        if let Some(pat) = expect["stdout_pattern"].as_str() {
            assert_eq!(pat, "^ck-[A-Za-z0-9+/]{162}$");
            assert!(out.len() == 165 && out.starts_with("ck-"), "{name}: {out}");
        }
        if let Some(f) = expect["file"].as_str() {
            let path = dir.join(f);
            assert_eq!(
                std::fs::read_to_string(&path).unwrap(),
                expect["file_content"].as_str().unwrap()
            );
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
                assert_eq!(
                    format!("{mode:04o}"),
                    expect["file_mode"].as_str().unwrap(),
                    "{name}"
                );
            }
        }
    }
}

/// Go's server signs with `crypto/ecdsa`, whose nonce is random (hedged), so the same
/// exchange hash signs differently each time; RFC 6979's deterministic nonce repeats.
/// Either way the signature must verify against the host key.
#[test]
fn host_key_signatures_are_randomized_like_gos_and_verify() {
    use russh::keys::signature::Verifier;
    use russh::keys::ssh_encoding::Decode;
    let key = chisel_core::keys::PrivateKey::from_seed(b"sign").host_key();
    let data = b"exchange hash";
    let a = key.sign(data).unwrap();
    let b = key.sign(data).unwrap();
    assert_ne!(a, b, "same signature twice: a deterministic nonce");
    for blob in [a, b] {
        let signature = russh::keys::ssh_key::Signature::decode(&mut &blob[..]).unwrap();
        Verifier::verify(key.ssh_key().public_key().key_data(), data, &signature).unwrap();
    }
}

/// crs-v00g: a case's scratch directory must not outlive the case; about a thousand of them
/// once built up in the temporary directory.
#[test]
fn a_scratch_dir_is_removed_when_dropped() {
    let scratch = Scratch::new("drop-guard");
    let dir = scratch.path().to_path_buf();
    std::fs::write(dir.join("f"), "x").unwrap();
    assert!(dir.is_dir());
    drop(scratch);
    assert!(!dir.exists(), "{} was left behind", dir.display());
}
