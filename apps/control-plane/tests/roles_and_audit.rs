//! The six roles (decision 0023 §3, 0010 §15.4) and the per-tenant audit chain (0023 §9).

mod common;

use axum::http::{Method, StatusCode};
use chisel_control_plane::audit;
use chisel_control_plane::data::AuditRow;
use chisel_control_plane::roles::{Permission, Role};
use common::*;
use serde_json::json;

#[test]
fn the_six_roles_and_what_they_may_do() {
    let names: Vec<_> = Role::ALL.iter().map(|r| r.as_str()).collect();
    assert_eq!(
        names,
        [
            "viewer",
            "editor",
            "approver",
            "fleet-admin",
            "tenant-owner",
            "auditor"
        ]
    );
    for role in Role::ALL {
        assert_eq!(Role::parse(role.as_str()), Some(role));
        assert!(role.allows(Permission::Read));
        assert_eq!(
            role.allows(Permission::ManageMembers),
            role == Role::TenantOwner
        );
        assert_eq!(
            role.allows(Permission::ManageFleets),
            role == Role::TenantOwner
        );
        let audits = matches!(role, Role::TenantOwner | Role::Auditor);
        assert_eq!(role.allows(Permission::ReadAudit), audits);
    }
}

#[tokio::test]
async fn each_role_is_held_to_its_permissions_over_the_api() {
    let (h, owner) = alpha().await;
    for (seed, role) in [
        (10u8, "viewer"),
        (11, "editor"),
        (12, "approver"),
        (13, "fleet-admin"),
        (14, "auditor"),
    ] {
        let name = format!("op-{role}");
        h.add_member(&owner, &name, role, &key(seed)).await;
        let token = h.login("alpha", &name, &key(seed)).await;
        let me = As::Cli(&token);
        assert_eq!(
            h.get("/api/v1/members", me).await.status,
            StatusCode::OK,
            "{role}"
        );
        assert_eq!(
            h.get("/api/v1/fleets", me).await.status,
            StatusCode::OK,
            "{role}"
        );
        let audit = h.get("/api/v1/audit", me).await.status;
        let want = if role == "auditor" {
            StatusCode::OK
        } else {
            StatusCode::FORBIDDEN
        };
        assert_eq!(audit, want, "{role} reads the audit");
        let fleet = h
            .post("/api/v1/fleets", me, json!({"name": format!("f-{role}")}))
            .await;
        assert_eq!(
            (fleet.status, fleet.code()),
            (StatusCode::FORBIDDEN, "forbidden"),
            "{role}"
        );
        let body = json!({"name": format!("x-{role}"), "role": "viewer", "keys": []});
        assert_eq!(
            h.post("/api/v1/members", me, body).await.status,
            StatusCode::FORBIDDEN,
            "{role}"
        );
    }
}

#[tokio::test]
async fn the_owner_changes_roles_and_removes_members() {
    let (h, owner) = alpha().await;
    let id = h.add_member(&owner, "val", "viewer", &key(3)).await;
    let path = format!("/api/v1/members/{id}");
    let patch = h
        .call(
            Method::PATCH,
            &path,
            As::Cli(&owner),
            Some(json!({"role": "approver"})),
        )
        .await;
    assert_eq!(patch.status, StatusCode::OK, "{}", patch.body);
    assert_eq!(h.get(&path, As::Cli(&owner)).await.body["role"], "approver");
    let token = h.login("alpha", "val", &key(3)).await;
    assert_eq!(
        h.call(Method::DELETE, &path, As::Cli(&owner), None)
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        h.get("/api/v1/me", As::Cli(&token)).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        h.get(&path, As::Cli(&owner)).await.status,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn a_tenant_keeps_an_owner() {
    let (h, owner) = alpha().await;
    let me = h.get("/api/v1/me", As::Cli(&owner)).await;
    let path = format!(
        "/api/v1/members/{}",
        me.body["operator"]["id"].as_str().unwrap()
    );
    let demote = h
        .call(
            Method::PATCH,
            &path,
            As::Cli(&owner),
            Some(json!({"role": "viewer"})),
        )
        .await;
    assert_eq!(
        (demote.status, demote.code()),
        (StatusCode::CONFLICT, "conflict")
    );
    let remove = h.call(Method::DELETE, &path, As::Cli(&owner), None).await;
    assert_eq!(remove.status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn names_and_roles_are_checked() {
    let (h, owner) = alpha().await;
    for body in [
        json!({"name": "", "role": "viewer", "keys": []}),
        json!({"name": "a/b", "role": "viewer", "keys": []}),
        json!({"name": "x".repeat(65), "role": "viewer", "keys": []}),
        json!({"name": "<script>", "role": "viewer", "keys": []}),
        json!({"name": "ok", "role": "admin", "keys": []}),
        json!({"name": "ok", "role": "viewer", "keys": ["not a key"]}),
    ] {
        let reply = h
            .post("/api/v1/members", As::Cli(&owner), body.clone())
            .await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{body}");
    }
    let dup = json!({"name": "ann", "role": "viewer", "keys": []});
    assert_eq!(
        h.post("/api/v1/members", As::Cli(&owner), dup).await.status,
        StatusCode::CONFLICT
    );
}

#[tokio::test]
async fn every_state_change_is_audited_in_a_chain() {
    let (h, owner) = alpha().await;
    let id = h.add_member(&owner, "val", "viewer", &key(3)).await;
    h.post("/api/v1/fleets", As::Cli(&owner), json!({"name": "edge"}))
        .await;
    let path = format!("/api/v1/members/{id}");
    h.call(
        Method::PATCH,
        &path,
        As::Cli(&owner),
        Some(json!({"role": "editor"})),
    )
    .await;
    h.post("/api/v1/logout", As::Cli(&owner), json!({})).await;
    let owner = h.login("alpha", "ann", &key(1)).await;

    let reply = h.get("/api/v1/audit", As::Cli(&owner)).await;
    assert_eq!(reply.status, StatusCode::OK);
    let rows: Vec<AuditRow> = reply.body["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(row)
        .collect();
    let actions: Vec<_> = rows.iter().map(|r| r.event.action.as_str()).collect();
    assert_eq!(
        actions,
        [
            "setup",
            "sign-in",
            "member.add",
            "fleet.create",
            "member.role",
            "sign-out",
            "sign-in"
        ]
    );
    assert!(rows.iter().all(|r| r.event.result == "ok"));
    assert!(
        rows[1].event.actor.starts_with("ann key SHA256:"),
        "{}",
        rows[1].event.actor
    );
    assert_eq!(audit::verify(&rows), Ok(()));
}

#[tokio::test]
async fn the_audit_names_its_head_to_pin() {
    let (h, owner) = alpha().await;
    let reply = h.get("/api/v1/audit", As::Cli(&owner)).await;
    assert_eq!(reply.status, StatusCode::OK);
    let last = reply.body["rows"]
        .as_array()
        .unwrap()
        .last()
        .map(row)
        .unwrap();
    assert_eq!(
        reply.body["head"],
        json!({"seq": last.seq, "hash": last.hash}),
        "an auditor pins the head, so a cut tail shows"
    );
}

#[test]
fn an_edited_or_missing_row_breaks_the_chain() {
    let mut rows = Vec::new();
    let mut prev = audit::GENESIS.to_string();
    for (seq, action) in (1..).zip(["setup", "sign-in", "member.add"]) {
        let event = chisel_control_plane::data::AuditEvent {
            actor: "ann".into(),
            action: action.into(),
            ..Default::default()
        };
        let hash = audit::row_hash(&prev, seq, 100 + seq, &event);
        rows.push(AuditRow {
            seq,
            at: 100 + seq,
            event,
            prev_hash: prev,
            hash: hash.clone(),
        });
        prev = hash;
    }
    assert_eq!(audit::verify(&rows), Ok(()));

    let mut edited = rows.clone();
    edited[1].event.actor = "mallory".into();
    assert_eq!(audit::verify(&edited), Err(2));

    let mut gap = rows.clone();
    gap.remove(1);
    assert_eq!(audit::verify(&gap), Err(3));

    let mut rehashed = rows;
    rehashed[1].event.actor = "mallory".into();
    rehashed[1].hash = audit::row_hash(&rehashed[1].prev_hash, 2, 102, &rehashed[1].event);
    assert_eq!(
        audit::verify(&rehashed),
        Err(3),
        "the next row still names the old hash"
    );
}

fn row(v: &serde_json::Value) -> AuditRow {
    let s = |k: &str| v[k].as_str().unwrap().to_string();
    AuditRow {
        seq: v["seq"].as_u64().unwrap(),
        at: v["at"].as_u64().unwrap(),
        event: chisel_control_plane::data::AuditEvent {
            actor: s("actor"),
            action: s("action"),
            object: s("object"),
            source: s("source"),
            result: s("result"),
        },
        prev_hash: s("prev_hash"),
        hash: s("hash"),
    }
}
