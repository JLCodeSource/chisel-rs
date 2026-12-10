//! The in-tree example extension (decision 0016 §10): it exercises the extension API and is the
//! first user the API's tests have. Needs the `ext` feature.
//!
//! It declares the capability `example` (versions 1 and 2) with two wire names:
//!
//! * the global request `example-echo` answers with the payload it was sent;
//! * the channel `example-stream` echoes every byte back until the peer closes.
//!
//! Its settings object (`extension_settings["example"]`) switches deliberate misbehaviour on
//! for tests: `{"decline": "reason"}` declines every session, `{"hang": true}` never answers a
//! request.
#![forbid(unsafe_code)]
#![cfg(feature = "ext")]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use chisel_core::ext::{
    AuditEvent, AuditOutcome, BoxFuture, Capability, Decision, Error, ExtChannel, Refusal,
    RefusalCode, Reply, ServerExtension, SessionCtx,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Register the example in `config`, without enabling it: name it in
/// `config.enabled_extensions` to run it.
pub fn register(config: &mut chisel_server::Config) {
    config.extensions.push(Arc::new(Example::new()));
}

/// The example extension: echoes.
#[derive(Default)]
pub struct Example {
    decline: Mutex<Option<String>>,
    hang: AtomicBool,
}

impl Example {
    pub fn new() -> Example {
        Example::default()
    }
}

impl ServerExtension for Example {
    fn capability(&self) -> Capability {
        Capability::new("example", &[1, 2]).with_wire_names(["example-echo", "example-stream"])
    }

    fn init(&self, settings: &Value) -> Result<(), Error> {
        *self.decline.lock().unwrap() = settings["decline"].as_str().map(str::to_owned);
        self.hang.store(
            settings["hang"].as_bool().unwrap_or(false),
            Ordering::Relaxed,
        );
        Ok(())
    }

    fn accept<'a>(&'a self, ctx: &'a SessionCtx, offered: &'a [u32]) -> BoxFuture<'a, Decision> {
        Box::pin(async move {
            if let Some(reason) = self.decline.lock().unwrap().clone() {
                return Decision::decline(reason);
            }
            let who = ctx.principal().map_or("anonymous", |p| p.identity());
            let best = offered.iter().max().copied().unwrap_or(1);
            Decision::accept(best).with_data(json!({ "Greeting": format!("hello {who}") }))
        })
    }

    fn global_request<'a>(
        &'a self,
        ctx: &'a SessionCtx,
        local: &'a str,
        payload: &'a [u8],
    ) -> BoxFuture<'a, Result<Reply, Refusal>> {
        Box::pin(async move {
            if local != "example-echo" {
                return Err(Refusal::new(RefusalCode::Invalid, "not a request"));
            }
            if self.hang.load(Ordering::Relaxed) {
                std::future::pending::<()>().await;
            }
            ctx.counter("echoes").add(1);
            ctx.audit(
                AuditEvent::new("echo", AuditOutcome::Ok)
                    .with_detail(format!("{} bytes", payload.len())),
            );
            Ok(Reply::new(payload.to_vec()))
        })
    }

    fn channel<'a>(
        &'a self,
        _ctx: &'a SessionCtx,
        local: &'a str,
        _payload: &'a [u8],
        channel: ExtChannel,
    ) -> BoxFuture<'a, Result<(), Refusal>> {
        Box::pin(async move {
            if local != "example-stream" {
                return Err(Refusal::new(RefusalCode::Invalid, "not a channel"));
            }
            let (mut read, mut write) = channel.split();
            let mut buf = [0u8; 4096];
            loop {
                match read.read(&mut buf).await {
                    Ok(0) | Err(_) => return Ok(()),
                    Ok(n) => {
                        if write.write_all(&buf[..n]).await.is_err() {
                            return Ok(());
                        }
                    }
                }
            }
        })
    }
}
