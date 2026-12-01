//! Proves the workspace links the chisel-patched russh (patch 3), not stock crates.io.
#[test]
fn links_patched_russh() {
    let reply = russh::server::GlobalRequestReply::Failure(b"nope".to_vec());
    assert!(matches!(
        reply,
        russh::server::GlobalRequestReply::Failure(_)
    ));
}
