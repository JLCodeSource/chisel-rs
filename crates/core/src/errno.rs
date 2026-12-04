//! OS error text, the starting point for Go's errno wording.

use std::io;

/// `err`'s message without the ` (os error N)` Rust appends to an OS error: the OS's own
/// text, which Go prints with its own casing and syscall prefix.
pub fn os_message(err: &io::Error) -> String {
    let mut text = err.to_string();
    if let Some(at) = text.find(" (os error ") {
        text.truncate(at);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_message_drops_only_the_os_error_suffix() {
        let os = io::Error::from_raw_os_error(2);
        assert!(!os_message(&os).contains("os error"), "{}", os_message(&os));
        assert!(os.to_string().starts_with(&os_message(&os)));
        let plain = io::Error::other("bad thing");
        assert_eq!(os_message(&plain), "bad thing");
    }
}
