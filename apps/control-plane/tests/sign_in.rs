//! Bootstrap and the CLI's sign-in (decision 0023 §3 bootstrap, §4 items 1 and 3), with a test
//! for each guard of threat model §4.19.

mod common;

use axum::http::{Method, StatusCode};
use chisel_control_plane::login;
use common::*;
use serde_json::json;
use ssh_key::HashAlg;

#[tokio::test]
async fn a_set_up_token_names_the_first_tenant_once() {
    let h = Harness::new();
    assert!(h.service.needs_setup().unwrap());
    let token = h.service.issue_setup_token();
    assert_eq!(token.len(), 64, "256 bits, in hex");
    let body = json!({"token": token, "tenant": "alpha", "operator": "ann", "public_key": public(&key(1))});
    let first = h.post("/api/v1/setup", As::Nobody, body.clone()).await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.body);
    assert!(!h.service.needs_setup().unwrap());

    let mut reuse = body;
    reuse["tenant"] = json!("beta");
    let second = h.post("/api/v1/setup", As::Nobody, reuse).await;
    assert_eq!(
        (second.status, second.code()),
        (StatusCode::UNAUTHORIZED, "setup-refused")
    );
}

#[tokio::test]
async fn a_wrong_set_up_token_is_refused() {
    let h = Harness::new();
    h.service.issue_setup_token();
    let body = json!({"token": "00".repeat(32), "tenant": "alpha", "operator": "ann", "public_key": public(&key(1))});
    let reply = h.post("/api/v1/setup", As::Nobody, body).await;
    assert_eq!(
        (reply.status, reply.code()),
        (StatusCode::UNAUTHORIZED, "setup-refused")
    );
    assert!(h.service.needs_setup().unwrap());
}

#[tokio::test]
async fn a_malformed_set_up_keeps_the_token() {
    let h = Harness::new();
    let token = h.service.issue_setup_token();
    for bad in [
        json!({"token": token, "tenant": "alpha", "operator": "ann", "public_key": "not a key"}),
        json!({"token": token, "tenant": "alpha", "operator": "ann", "ca": "not a key"}),
    ] {
        let reply = h.post("/api/v1/setup", As::Nobody, bad).await;
        assert_eq!(
            (reply.status, reply.code()),
            (StatusCode::BAD_REQUEST, "bad-request"),
            "{}",
            reply.body
        );
    }
    let body = json!({"token": token, "tenant": "alpha", "operator": "ann", "public_key": public(&key(1))});
    let reply = h.post("/api/v1/setup", As::Nobody, body).await;
    assert_eq!(
        reply.status,
        StatusCode::OK,
        "the token survives: {}",
        reply.body
    );
}

#[tokio::test]
async fn a_registered_key_signs_in() {
    let (h, token) = alpha().await;
    assert_eq!(token.len(), 64);
    let me = h.get("/api/v1/me", As::Cli(&token)).await;
    assert_eq!(me.status, StatusCode::OK, "{}", me.body);
    assert_eq!(me.body["operator"]["name"], "ann");
    assert_eq!(me.body["operator"]["role"], "tenant-owner");
    assert_eq!(me.body["tenant"], "alpha");
    assert_eq!(me.body["session"]["kind"], "cli");
}

#[tokio::test]
async fn the_challenge_names_the_service_and_the_time() {
    let (h, _) = alpha().await;
    let (_, text) = h.challenge("alpha", "ann").await;
    assert!(text.starts_with("chisel-control-login\n"), "{text}");
    assert!(text.contains(&format!("service: {ORIGIN}\n")), "{text}");
    assert!(text.contains(&format!("time: {START}\n")), "{text}");
    assert_eq!(login::namespace(DOMAIN), "chisel-control-login@chisel.test");
}

#[tokio::test]
async fn a_replayed_signature_is_refused() {
    let (h, _) = alpha().await;
    let (id, text) = h.challenge("alpha", "ann").await;
    let signature = login::sign(&key(1), DOMAIN, &text).unwrap();
    assert_eq!(h.answer(&id, &signature, None).await.status, StatusCode::OK);
    let replay = h.answer(&id, &signature, None).await;
    assert_eq!(
        (replay.status, replay.code()),
        (StatusCode::UNAUTHORIZED, "sign-in-refused")
    );
}

#[tokio::test]
async fn a_signature_in_another_namespace_is_refused() {
    let (h, _) = alpha().await;
    let (id, text) = h.challenge("alpha", "ann").await;
    let sig = key(1)
        .sign(
            "chisel-fleet-bundle@chisel.test",
            HashAlg::Sha512,
            text.as_bytes(),
        )
        .unwrap()
        .to_pem(ssh_key::LineEnding::LF)
        .unwrap();
    let reply = h.answer(&id, &sig, None).await;
    assert_eq!(
        (reply.status, reply.code()),
        (StatusCode::UNAUTHORIZED, "sign-in-refused")
    );
}

#[tokio::test]
async fn a_signature_of_other_text_is_refused() {
    let (h, _) = alpha().await;
    let (id, _) = h.challenge("alpha", "ann").await;
    let (_, other) = h.challenge("alpha", "ann").await;
    let sig = login::sign(&key(1), DOMAIN, &other).unwrap();
    assert_eq!(
        h.answer(&id, &sig, None).await.status,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn a_challenge_lives_sixty_seconds() {
    let (h, _) = alpha().await;
    let (id, text) = h.challenge("alpha", "ann").await;
    h.clock.advance(login::CHALLENGE_TTL + 1);
    let sig = login::sign(&key(1), DOMAIN, &text).unwrap();
    assert_eq!(
        h.answer(&id, &sig, None).await.status,
        StatusCode::UNAUTHORIZED
    );

    let (id, text) = h.challenge("alpha", "ann").await;
    h.clock.advance(login::CHALLENGE_TTL);
    let sig = login::sign(&key(1), DOMAIN, &text).unwrap();
    assert_eq!(h.answer(&id, &sig, None).await.status, StatusCode::OK);
}

#[tokio::test]
async fn an_unregistered_key_is_refused_and_audited() {
    let (h, token) = alpha().await;
    let reply = h.try_login("alpha", "ann", &key(9), None).await;
    assert_eq!(
        (reply.status, reply.code()),
        (StatusCode::UNAUTHORIZED, "sign-in-refused")
    );
    let audit = h.get("/api/v1/audit", As::Cli(&token)).await;
    let rows = audit.body["rows"].as_array().unwrap();
    assert!(
        rows.iter()
            .any(|r| r["action"] == "sign-in" && r["result"] == "refused: key"),
        "{}",
        audit.body
    );
}

#[tokio::test]
async fn a_refusal_does_not_say_whether_the_tenant_or_operator_exists() {
    let (h, _) = alpha().await;
    let wrong_key = h.try_login("alpha", "ann", &key(9), None).await;
    let no_operator = h.try_login("alpha", "zed", &key(1), None).await;
    let no_tenant = h.try_login("gamma", "ann", &key(1), None).await;
    for r in [&wrong_key, &no_operator, &no_tenant] {
        assert_eq!((r.status, &r.body), (wrong_key.status, &wrong_key.body));
    }
}

#[tokio::test]
async fn the_cli_session_ends_after_twelve_hours() {
    let (h, token) = alpha().await;
    h.clock.advance(12 * 3600 - 1);
    assert_eq!(
        h.get("/api/v1/me", As::Cli(&token)).await.status,
        StatusCode::OK
    );
    h.clock.advance(1);
    let me = h.get("/api/v1/me", As::Cli(&token)).await;
    assert_eq!(
        (me.status, me.code()),
        (StatusCode::UNAUTHORIZED, "sign-in-required")
    );
}

#[tokio::test]
async fn sign_out_and_sign_out_everywhere_revoke_server_side() {
    let (h, first) = alpha().await;
    let second = h.login("alpha", "ann", &key(1)).await;
    let third = h.login("alpha", "ann", &key(1)).await;
    assert_eq!(
        h.post("/api/v1/logout", As::Cli(&first), json!({}))
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        h.get("/api/v1/me", As::Cli(&first)).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        h.get("/api/v1/me", As::Cli(&second)).await.status,
        StatusCode::OK
    );
    assert_eq!(
        h.post("/api/v1/logout/all", As::Cli(&second), json!({}))
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        h.get("/api/v1/me", As::Cli(&second)).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        h.get("/api/v1/me", As::Cli(&third)).await.status,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn a_session_token_is_stored_only_as_its_hash() {
    let path = std::env::temp_dir().join(format!(
        "chisel-cp-{}.sqlite",
        chisel_control_plane::ids::secret()
    ));
    let h = Harness::with(Some(path.clone()), None);
    h.setup("alpha", "ann", &key(1)).await;
    let token = h.login("alpha", "ann", &key(1)).await;
    drop(h);
    let mut bytes = std::fs::read(&path).unwrap();
    for suffix in ["-wal", "-shm"] {
        if let Ok(more) = std::fs::read(format!("{}{suffix}", path.display())) {
            bytes.extend(more);
        }
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
    std::fs::remove_file(&path).unwrap();
    let text = String::from_utf8_lossy(&bytes);
    assert!(!text.contains(&token), "the raw token is in the database");
    let hash = chisel_control_plane::ids::sha256_hex(token.as_bytes());
    assert!(
        text.contains(&hash),
        "the token's hash is not in the database"
    );
}

#[tokio::test]
async fn there_is_no_password_path() {
    let h = Harness::new();
    let token = h.service.issue_setup_token();
    let body = json!({"token": token, "tenant": "alpha", "operator": "ann", "password": "hunter2"});
    assert_eq!(
        h.post("/api/v1/setup", As::Nobody, body).await.status,
        StatusCode::BAD_REQUEST
    );
    h.setup("alpha", "ann", &key(1)).await;
    let (id, _) = h.challenge("alpha", "ann").await;
    let body = json!({"id": id, "password": "hunter2"});
    assert_eq!(
        h.post("/api/v1/login", As::Nobody, body).await.status,
        StatusCode::BAD_REQUEST
    );
    let body = json!({"tenant": "alpha", "operator": "ann", "password": "hunter2"});
    let reply = h.post("/api/v1/login/challenge", As::Nobody, body).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_cli_token_is_not_a_browser_cookie() {
    let (h, token) = alpha().await;
    let me = h.get("/api/v1/me", As::Browser(&token)).await;
    assert_eq!(me.status, StatusCode::UNAUTHORIZED);
}

mod certificates {
    use super::*;

    /// Tenant alpha with a CA (key 5) and an operator `cat` with no key of their own.
    async fn with_ca() -> (Harness, String) {
        let (h, owner) = alpha().await;
        let reply = h
            .post(
                "/api/v1/cas",
                As::Cli(&owner),
                json!({"public_key": public(&key(5))}),
            )
            .await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        let body = json!({"name": "cat", "role": "viewer", "keys": []});
        assert_eq!(
            h.post("/api/v1/members", As::Cli(&owner), body)
                .await
                .status,
            StatusCode::OK
        );
        (h, owner)
    }

    fn valid() -> (u64, u64) {
        (START - 60, START + 3600)
    }

    #[tokio::test]
    async fn a_certificate_from_the_tenants_ca_signs_in() {
        let (h, _) = with_ca().await;
        let cert = certificate(&key(5), &key(6), &["alpha/cat"], "cat-1", valid());
        let reply = h.try_login("alpha", "cat", &key(6), Some(&cert)).await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    }

    /// `cat` signed in by certificate `cat-1`, through the CLI and a browser it approved.
    async fn cat_signed_in(h: &Harness) -> (String, String) {
        let cert = certificate(&key(5), &key(6), &["alpha/cat"], "cat-1", valid());
        let reply = h.try_login("alpha", "cat", &key(6), Some(&cert)).await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        let cli = reply.body["token"].as_str().unwrap().to_string();
        let browser = h.browser_login(&cli).await;
        (cli, browser)
    }

    async fn signed_in(h: &Harness, cli: &str, browser: &str) -> (StatusCode, StatusCode) {
        let cli = h.get("/api/v1/me", As::Cli(cli)).await.status;
        (cli, h.get("/api/v1/me", As::Browser(browser)).await.status)
    }

    #[tokio::test]
    async fn revoking_a_key_id_ends_the_sessions_it_opened() {
        let (h, owner) = with_ca().await;
        let (cli, browser) = cat_signed_in(&h).await;
        let other = json!({"key_id": "someone-else"});
        h.post("/api/v1/revoked-key-ids", As::Cli(&owner), other)
            .await;
        assert_eq!(
            signed_in(&h, &cli, &browser).await,
            (StatusCode::OK, StatusCode::OK)
        );
        let revoke = json!({"key_id": "cat-1"});
        assert_eq!(
            h.post("/api/v1/revoked-key-ids", As::Cli(&owner), revoke)
                .await
                .status,
            StatusCode::OK
        );
        let gone = (StatusCode::UNAUTHORIZED, StatusCode::UNAUTHORIZED);
        assert_eq!(signed_in(&h, &cli, &browser).await, gone);
        assert_eq!(
            h.get("/api/v1/me", As::Cli(&owner)).await.status,
            StatusCode::OK
        );
    }

    #[tokio::test]
    async fn removing_a_ca_ends_the_sessions_its_certificates_opened() {
        let (h, owner) = with_ca().await;
        let (cli, browser) = cat_signed_in(&h).await;
        let cas = h.get("/api/v1/cas", As::Cli(&owner)).await;
        let id = cas.body["cas"][0]["id"].as_str().unwrap().to_string();
        let gone = h
            .call(
                Method::DELETE,
                &format!("/api/v1/cas/{id}"),
                As::Cli(&owner),
                None,
            )
            .await;
        assert_eq!(gone.status, StatusCode::OK);
        let ended = (StatusCode::UNAUTHORIZED, StatusCode::UNAUTHORIZED);
        assert_eq!(signed_in(&h, &cli, &browser).await, ended);
        assert_eq!(
            h.get("/api/v1/me", As::Cli(&owner)).await.status,
            StatusCode::OK
        );
    }

    #[tokio::test]
    async fn a_certificate_from_another_ca_is_refused() {
        let (h, _) = with_ca().await;
        let cert = certificate(&key(7), &key(6), &["alpha/cat"], "cat-1", valid());
        assert_eq!(
            h.try_login("alpha", "cat", &key(6), Some(&cert))
                .await
                .status,
            StatusCode::UNAUTHORIZED
        );
    }

    #[tokio::test]
    async fn an_expired_certificate_is_refused() {
        let (h, _) = with_ca().await;
        let cert = certificate(
            &key(5),
            &key(6),
            &["alpha/cat"],
            "cat-1",
            (START - 7200, START - 1),
        );
        assert_eq!(
            h.try_login("alpha", "cat", &key(6), Some(&cert))
                .await
                .status,
            StatusCode::UNAUTHORIZED
        );
    }

    #[tokio::test]
    async fn a_certificate_for_another_principal_is_refused() {
        let (h, _) = with_ca().await;
        for principals in [&["alpha/ann"][..], &["beta/cat"], &["cat"], &[]] {
            let cert = certificate(&key(5), &key(6), principals, "cat-1", valid());
            let reply = h.try_login("alpha", "cat", &key(6), Some(&cert)).await;
            assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{principals:?}");
        }
    }

    #[tokio::test]
    async fn a_revoked_key_id_is_refused() {
        let (h, owner) = with_ca().await;
        let reply = h
            .post(
                "/api/v1/revoked-key-ids",
                As::Cli(&owner),
                json!({"key_id": "cat-1"}),
            )
            .await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        let cert = certificate(&key(5), &key(6), &["alpha/cat"], "cat-1", valid());
        assert_eq!(
            h.try_login("alpha", "cat", &key(6), Some(&cert))
                .await
                .status,
            StatusCode::UNAUTHORIZED
        );
    }

    #[tokio::test]
    async fn a_certificate_signed_by_another_key_than_the_signature_is_refused() {
        let (h, _) = with_ca().await;
        let cert = certificate(&key(5), &key(6), &["alpha/cat"], "cat-1", valid());
        let reply = h.try_login("alpha", "cat", &key(8), Some(&cert)).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn a_host_certificate_is_refused() {
        let (h, _) = with_ca().await;
        let mut b = ssh_key::certificate::Builder::new(
            [7u8; 16],
            key(6).public_key().key_data().clone(),
            valid().0,
            valid().1,
        )
        .unwrap();
        b.cert_type(ssh_key::certificate::CertType::Host).unwrap();
        b.key_id("cat-1")
            .unwrap()
            .valid_principal("alpha/cat")
            .unwrap();
        let cert = b.sign(&key(5)).unwrap();
        assert_eq!(
            h.try_login("alpha", "cat", &key(6), Some(&cert))
                .await
                .status,
            StatusCode::UNAUTHORIZED
        );
    }

    #[tokio::test]
    async fn a_certificate_with_a_critical_option_is_refused() {
        let (h, _) = with_ca().await;
        let mut b = ssh_key::certificate::Builder::new(
            [7u8; 16],
            key(6).public_key().key_data().clone(),
            valid().0,
            valid().1,
        )
        .unwrap();
        b.cert_type(ssh_key::certificate::CertType::User).unwrap();
        b.key_id("cat-1")
            .unwrap()
            .valid_principal("alpha/cat")
            .unwrap();
        b.critical_option("force-command", "true").unwrap();
        let cert = b.sign(&key(5)).unwrap();
        assert_eq!(
            h.try_login("alpha", "cat", &key(6), Some(&cert))
                .await
                .status,
            StatusCode::UNAUTHORIZED
        );
    }

    #[tokio::test]
    async fn removing_the_ca_stops_its_certificates() {
        let (h, owner) = with_ca().await;
        let cas = h.get("/api/v1/cas", As::Cli(&owner)).await;
        let id = cas.body["cas"][0]["id"].as_str().unwrap().to_string();
        let gone = h
            .call(
                Method::DELETE,
                &format!("/api/v1/cas/{id}"),
                As::Cli(&owner),
                None,
            )
            .await;
        assert_eq!(gone.status, StatusCode::OK, "{}", gone.body);
        let cert = certificate(&key(5), &key(6), &["alpha/cat"], "cat-1", valid());
        assert_eq!(
            h.try_login("alpha", "cat", &key(6), Some(&cert))
                .await
                .status,
            StatusCode::UNAUTHORIZED
        );
    }
}
