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

/// Build version, as Go's `share.BuildVersion` (`share/version.go:16-36`): the
/// `CHISEL_BUILD_VERSION` stamp when compiling (release archives); otherwise the crate
/// version for a packaged crate (`cargo install chisel-rs`, like `go install pkg@version`);
/// otherwise `0.0.0-src` for a git checkout. build.rs decides, see src/build_version.rs.
pub const BUILD_VERSION: &str = env!("CHISEL_RESOLVED_VERSION");

pub mod config;
pub mod duration;
pub mod keepalive;
pub mod keys;
pub mod lifecycle;
pub mod log;
pub mod pid;
pub mod remote;
pub mod signal;
pub mod tls;
