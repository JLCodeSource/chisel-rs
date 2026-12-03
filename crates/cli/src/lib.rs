//! Embed chisel, a fast TCP/UDP tunnel over HTTP secured via SSH, wire-compatible with
//! [jpillora/chisel](https://github.com/jpillora/chisel). The API mirrors Go's `server` and
//! `client` packages (decision 0004 in the repository's `docs/decisions`).
//!
//! The `server` and `client` features (both on by default) gate the two modules; `cli`
//! (on by default) builds the `chisel` binary and is not needed to embed.

/// The build version, as `chisel --version` prints it.
pub const VERSION: &str = chisel_core::BUILD_VERSION;

/// A chisel server: Go's `server` package.
#[cfg(feature = "server")]
pub mod server {
    pub use chisel_server::{Config, Error, Server, TlsConfig, User};
}

/// A chisel client: Go's `client` package.
#[cfg(feature = "client")]
pub mod client {
    pub use chisel_client::{Client, Config, Error, TlsConfig};
}
