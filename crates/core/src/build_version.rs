//! How the build version is chosen (Go: `share/version.go:24-36`, behaviour B-002).
//!
//! `build.rs` includes this file by path and passes its answer to the crate as
//! `CHISEL_RESOLVED_VERSION`; the library compiles it only for the unit tests below.

use std::path::Path;

/// The version of an unstamped source build, as in Go (`share/version.go:16`).
pub const SOURCE_VERSION: &str = "0.0.0-src";

/// cargo writes this file into every crate it packages from a git checkout (so into
/// everything on crates.io from this repo); it never exists in the checkout itself.
pub const PACKAGED_MARKER: &str = ".cargo_vcs_info.json";

/// Whether the crate at `manifest_dir` was unpacked from a `.crate` (crates.io,
/// `cargo install chisel-rs`) rather than built from a git checkout.
pub fn is_packaged(manifest_dir: &Path) -> bool {
    manifest_dir.join(PACKAGED_MARKER).is_file()
}

/// The stamped version wins (`CHISEL_BUILD_VERSION`, Go's `-ldflags -X`). Otherwise
/// a packaged build reports its crate version, as `go install pkg@version` reports
/// the module version, and a source build reports [`SOURCE_VERSION`].
pub fn build_version<'a>(
    stamped: Option<&'a str>,
    packaged: bool,
    crate_version: &'a str,
) -> &'a str {
    match stamped {
        Some(v) => v,
        None if packaged => crate_version,
        None => SOURCE_VERSION,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_build_reports_the_go_source_version() {
        assert_eq!(build_version(None, false, "0.1.0"), "0.0.0-src");
    }

    #[test]
    fn packaged_build_reports_the_crate_version() {
        assert_eq!(build_version(None, true, "0.1.0"), "0.1.0");
    }

    #[test]
    fn stamped_version_wins_over_everything() {
        assert_eq!(build_version(Some("1.2.3"), false, "0.1.0"), "1.2.3");
        assert_eq!(build_version(Some("1.2.3"), true, "0.1.0"), "1.2.3");
    }

    #[test]
    fn the_marker_file_means_packaged() {
        let dir = std::env::temp_dir().join(format!("chisel-build-version-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!is_packaged(&dir));
        std::fs::write(dir.join(PACKAGED_MARKER), "{}").unwrap();
        assert!(is_packaged(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn this_checkout_is_not_packaged() {
        assert!(!is_packaged(Path::new(env!("CARGO_MANIFEST_DIR"))));
    }
}
