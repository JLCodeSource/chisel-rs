use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chisel_core::keys::{
    FingerprintMatch, PrivateKey, fingerprint_md5, legacy_md5_notice, verify_fingerprint,
};

fn blob(seed: &str) -> Vec<u8> {
    let line = PrivateKey::from_seed(seed.as_bytes()).public_key();
    STANDARD.decode(line.split(' ').nth(1).unwrap()).unwrap()
}

#[test]
fn empty_expectation_accepts_any_key() {
    assert_eq!(
        verify_fingerprint("", &blob("a")),
        Ok(FingerprintMatch::Unchecked)
    );
}

#[test]
fn sha256_fingerprint_matches_only_its_key() {
    let fp = PrivateKey::from_seed(b"a").fingerprint();
    assert_eq!(
        verify_fingerprint(&fp, &blob("a")),
        Ok(FingerprintMatch::Sha256)
    );
    let err = verify_fingerprint(&fp, &blob("b")).unwrap_err();
    assert_eq!(
        err,
        format!(
            "Invalid fingerprint ({})",
            PrivateKey::from_seed(b"b").fingerprint()
        )
    );
}

#[test]
fn legacy_md5_requires_the_full_colon_form() {
    let md5 = fingerprint_md5(&blob("a"));
    assert_eq!(md5.len(), 47);
    assert_eq!(
        verify_fingerprint(&md5, &blob("a")),
        Ok(FingerprintMatch::LegacyMd5 {
            sha256: PrivateKey::from_seed(b"a").fingerprint()
        })
    );
    let err = verify_fingerprint(&md5[..md5.len() - 3], &blob("a")).unwrap_err();
    assert_eq!(err, format!("Invalid fingerprint ({md5})"));
    assert!(verify_fingerprint(&fingerprint_md5(&blob("b")), &blob("a")).is_err());
}

#[test]
fn legacy_md5_notice_is_produced_whether_or_not_the_fingerprint_matches() {
    let wrong = fingerprint_md5(&blob("b"));
    let sha = PrivateKey::from_seed(b"a").fingerprint();
    assert_eq!(
        legacy_md5_notice(&wrong, &blob("a")),
        Some(format!(
            "Specified deprecated MD5 fingerprint ({wrong}), please update to the new SHA256 fingerprint: {sha}"
        ))
    );
    assert_eq!(legacy_md5_notice(&sha, &blob("a")), None);
    assert_eq!(legacy_md5_notice("", &blob("a")), None);
}
