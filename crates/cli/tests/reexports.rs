//! Pins the names `chisel_rs` re-exports, one `use` per item, so dropping one from a
//! `pub use` list in `crates/cli/src/lib.rs` is a compile error naming the item.
//! cargo-semver-checks cannot catch that: rustdoc JSON does not describe re-exports.
//!
//! Within 0.2.x names may only be added (decision 0004). Removing one means a 0.3 bump,
//! never an edit to this test. A name added to a `pub use` list is added here too.

use std::any::type_name;

/// Names a type, so each `use` below is used.
fn named<T: ?Sized>() -> &'static str {
    type_name::<T>()
}

#[test]
fn the_crate_root_keeps_its_names() {
    use chisel_rs::VERSION;

    let _: &str = VERSION;
}

#[test]
fn chisel_rs_log_keeps_its_names() {
    use chisel_rs::log::{Level, LogSink, Record};

    for name in [named::<Level>(), named::<LogSink>(), named::<Record<'_>>()] {
        assert!(!name.is_empty());
    }
}

#[cfg(feature = "server")]
#[test]
fn chisel_rs_server_keeps_its_names() {
    use chisel_rs::server::{Config, Error, Server, TlsConfig, User};

    for name in [
        named::<Config>(),
        named::<Error>(),
        named::<Server>(),
        named::<TlsConfig>(),
        named::<User>(),
    ] {
        assert!(!name.is_empty());
    }
}

#[cfg(feature = "client")]
#[test]
fn chisel_rs_client_keeps_its_names() {
    use chisel_rs::client::{Client, Config, Error, TlsConfig};

    for name in [
        named::<Client>(),
        named::<Config>(),
        named::<Error>(),
        named::<TlsConfig>(),
    ] {
        assert!(!name.is_empty());
    }
}
