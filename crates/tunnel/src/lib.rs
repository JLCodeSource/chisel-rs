//! Shared WebSocket plumbing for the chisel client and server.
//!
//! chisel runs SSH over a WebSocket: every write becomes one binary message and reads
//! are a plain byte stream (docs/protocol.md §2.5). [`WsStream`] is that adapter and
//! [`ws_upgrade`] is the client side of the upgrade.
//!
//! This crate is an internal building block of the [chisel-rs](https://crates.io/crates/chisel-rs)
//! binary, published only so that `cargo install chisel-rs` works. It has no stable API yet:
//! any release may change it.

mod socks;
mod socks_relay;
mod socks_udp;
pub mod ssh;
pub mod stats;
pub mod tcp;
pub mod udp;
mod ws;

pub use socks::{DESTINATION as SOCKS_DESTINATION, serve as serve_socks};
pub use socks_relay::{Log, OpenFailure, OpenKind, open_error_text, serve_udpsocks};
pub use socks_udp::{
    UDP_DESTINATION as SOCKS_UDP_DESTINATION, limits_from_env as socks_udp_limits,
    serve_exit as serve_socks_udp,
};
pub use ws::{
    MAX_HEAD, PROTOCOL_VERSION, WsStream, read_head, ws_accept, ws_upgrade, ws_upgrade_tls,
};
