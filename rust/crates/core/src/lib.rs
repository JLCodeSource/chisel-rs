//! Shared types for chisel-rs: version, (later) settings, remote parsing, crypto.

pub mod users;

/// Build version. Go's `share.BuildVersion` defaults to `0.0.0-src` and is overridden
/// at release time; here set `CHISEL_BUILD_VERSION` when compiling.
pub const BUILD_VERSION: &str = match option_env!("CHISEL_BUILD_VERSION") {
    Some(v) => v,
    None => "0.0.0-src",
};

pub mod keys;
