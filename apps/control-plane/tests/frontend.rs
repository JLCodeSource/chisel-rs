//! The frontend: the placeholder until G1, or a build's static files, and the control API's
//! root (decision 0023 §1, §12 C1).

mod common;

use axum::http::{StatusCode, header};
use chisel_control_plane::frontend;
use common::*;

#[tokio::test]
async fn the_placeholder_is_served_with_no_build() {
    let h = Harness::new();
    let reply = h.get("/", As::Nobody).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(
        reply.headers[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/html")
    );
    assert_eq!(reply.body.as_str().unwrap(), frontend::PLACEHOLDER);
    assert!(
        !frontend::PLACEHOLDER.contains("<script"),
        "the CSP forbids inline script"
    );
}

#[tokio::test]
async fn the_api_says_what_it_is() {
    let h = Harness::new();
    let reply = h.get("/api/v1", As::Nobody).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body["api"], "chisel-control");
    assert_eq!(reply.body["version"], 1);
    let missing = h.get("/api/v1/nothing-here", As::Nobody).await;
    assert_eq!(
        (missing.status, missing.code()),
        (StatusCode::NOT_FOUND, "not-found")
    );
}

fn build() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "chisel-cp-ui-{}",
        chisel_control_plane::ids::secret()
    ));
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::write(dir.join("index.html"), "<!doctype html><title>ui</title>").unwrap();
    std::fs::write(dir.join("assets/app.js"), "console.log(1)").unwrap();
    std::fs::write(dir.join("assets/app.css"), "body{}").unwrap();
    dir
}

#[test]
fn a_build_serves_its_files_and_routes_to_index() {
    let dir = build();
    let get = |p: &str| frontend::asset(Some(&dir), p);
    assert_eq!(
        get("assets/app.js"),
        Some((b"console.log(1)".to_vec(), "text/javascript; charset=utf-8"))
    );
    assert_eq!(get("assets/app.css").unwrap().1, "text/css; charset=utf-8");
    let index = (
        b"<!doctype html><title>ui</title>".to_vec(),
        "text/html; charset=utf-8",
    );
    assert_eq!(get(""), Some(index.clone()));
    assert_eq!(
        get("fleets/edge"),
        Some(index.clone()),
        "the frontend's own routes"
    );
    assert_eq!(get("assets"), Some(index), "a directory is not a file");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_path_never_leaves_the_build() {
    let dir = build();
    let outside = dir.parent().unwrap().join(format!(
        "{}-secret",
        dir.file_name().unwrap().to_str().unwrap()
    ));
    std::fs::write(&outside, "secret").unwrap();
    let name = outside.file_name().unwrap().to_str().unwrap().to_string();
    for path in [
        format!("../{name}"),
        format!("assets/../../{name}"),
        outside.display().to_string(),
    ] {
        let got = frontend::asset(Some(&dir), &path);
        assert!(
            got.is_none_or(|(bytes, _)| bytes != b"secret"),
            "{path} leaked the secret"
        );
    }
    std::fs::remove_file(&outside).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn the_service_serves_the_build() {
    let dir = build();
    let h = Harness::with(None, Some(dir.clone()));
    let reply = h.get("/assets/app.js", As::Nobody).await;
    assert_eq!(
        (reply.status, reply.body.as_str().unwrap()),
        (StatusCode::OK, "console.log(1)")
    );
    let route = h.get("/fleets/edge", As::Nobody).await;
    assert_eq!(
        route.body.as_str().unwrap(),
        "<!doctype html><title>ui</title>"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
