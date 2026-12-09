//! The types extensions negotiate and serve with (decision 0016 §3, §5; crs-6thm).
#![cfg(feature = "ext")]

use chisel_core::ext::{
    Capability, Decision, ExtChannel, MAX_CHANNELS, MAX_PAYLOAD, ServerExtension,
};
use chisel_core::ext::{Error, SessionCtx, SessionFacts};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[test]
fn the_core_limits_are_the_defaults_and_an_extension_may_only_lower_them() {
    let cap = Capability::new("demo", &[1]);
    assert_eq!(
        (cap.max_payload(), cap.max_channels()),
        (MAX_PAYLOAD, MAX_CHANNELS)
    );
    assert_eq!(MAX_PAYLOAD, 64 * 1024);
    assert_eq!(MAX_CHANNELS, 8);
    let lowered = Capability::new("demo", &[1])
        .with_max_payload(100)
        .with_max_channels(2);
    assert_eq!((lowered.max_payload(), lowered.max_channels()), (100, 2));
    let raised = Capability::new("demo", &[1])
        .with_max_payload(MAX_PAYLOAD + 1)
        .with_max_channels(MAX_CHANNELS + 1);
    assert_eq!(
        (raised.max_payload(), raised.max_channels()),
        (MAX_PAYLOAD, MAX_CHANNELS)
    );
}

#[test]
fn a_decision_carries_a_version_and_optional_data_or_a_reason() {
    match Decision::accept(2).with_data(serde_json::json!({"k": 1})) {
        Decision::Accept { version, data } => {
            assert_eq!(version, 2);
            assert_eq!(data, Some(serde_json::json!({"k": 1})));
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(Decision::decline("no grant"), Decision::Decline(r) if r == "no grant"));
}

#[tokio::test]
async fn an_ext_channel_is_a_byte_stream_that_splits() {
    let (a, b) = tokio::io::duplex(64);
    let mut ours = ExtChannel::new(a);
    let (mut read, mut write) = ExtChannel::new(b).split();
    ours.write_all(b"to-peer").await.unwrap();
    write.write_all(b"to-us").await.unwrap();
    let mut got = [0u8; 7];
    read.read_exact(&mut got).await.unwrap();
    assert_eq!(&got, b"to-peer");
    let mut back = [0u8; 5];
    ours.read_exact(&mut back).await.unwrap();
    assert_eq!(&back, b"to-us");
}

/// A bare extension implements only what 0016 §3 says is required; the rest has defaults that
/// agree the highest version, refuse requests and close channels.
struct Bare;

impl ServerExtension for Bare {
    fn capability(&self) -> Capability {
        Capability::new("bare", &[1, 3])
    }
    fn init(&self, _: &serde_json::Value) -> Result<(), Error> {
        Ok(())
    }
}

#[tokio::test]
async fn the_defaults_agree_the_highest_and_refuse_requests_and_channels() {
    let ctx = SessionCtx::new(1, None, SessionFacts::new(None, 0));
    let bare = Bare;
    assert!(matches!(
        bare.accept(&ctx, &[1, 3]).await,
        Decision::Accept {
            version: 3,
            data: None
        }
    ));
    assert!(bare.global_request(&ctx, "x", b"").await.is_err());
    let (a, _b) = tokio::io::duplex(8);
    assert!(
        bare.channel(&ctx, "x", b"", ExtChannel::new(a))
            .await
            .is_err()
    );
}

#[test]
fn a_session_context_shows_the_session_and_no_principal_when_there_is_none() {
    let ctx = SessionCtx::new(7, None, SessionFacts::new(None, 2));
    assert_eq!(ctx.id(), 7);
    assert!(ctx.principal().is_none());
    assert_eq!(ctx.facts().version(), 2);
}
