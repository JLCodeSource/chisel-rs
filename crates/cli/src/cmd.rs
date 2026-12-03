//! The `chisel server` and `chisel client` subcommands, built on the public API.

pub mod client;
mod headers;
pub mod server;

/// A flag or env value that is set and non-empty: Go treats an empty one as unset. The
/// library does too, so plain copies into a config need no check; only fallbacks do.
fn non_empty(v: Option<&str>) -> Option<&str> {
    v.filter(|v| !v.is_empty())
}
