//! TLS configuration shared by the chisel client and server (Go's `crypto/tls` setup).

use std::io;

/// Go's text for a failed file operation: `open <path>: no such file or directory`.
pub fn go_io_error(_op: &str, _path: &str, _err: &io::Error) -> String {
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn io_errors_read_like_gos_path_errors() {
        let missing = std::fs::read("/definitely/not/here").unwrap_err();
        assert_eq!(
            go_io_error("open", "/definitely/not/here", &missing),
            "open /definitely/not/here: no such file or directory"
        );
    }

    #[test]
    fn io_errors_without_an_os_code_are_kept_whole() {
        let err = io::Error::other("boom");
        assert_eq!(go_io_error("open", "x", &err), "open x: boom");
    }
}
