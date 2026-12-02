//! Shared types for chisel-rs: the build version, the protocol config, remotes, users, keys,
//! TLS, durations, keepalive, logging, pid files and signals.
//!
//! This crate is an internal building block of the [chisel-rs](https://crates.io/crates/chisel-rs)
//! binary, published only so that `cargo install chisel-rs` works. It has no stable API yet:
//! any release may change it.

#[cfg(test)]
mod build_version;
mod go_regex;
mod json;
pub mod users;

/// Build version. Go's `share.BuildVersion` defaults to `0.0.0-src` and is overridden
/// at release time; here set `CHISEL_BUILD_VERSION` when compiling.
pub const BUILD_VERSION: &str = match option_env!("CHISEL_BUILD_VERSION") {
    Some(v) => v,
    None => "0.0.0-src",
};

pub mod config;
pub mod duration;
pub mod keepalive;
pub mod keys;
pub mod log;
pub mod pid;
pub mod remote;
pub mod signal;
pub mod tls;
