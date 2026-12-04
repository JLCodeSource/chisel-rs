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

/// Go's `syscall.Errno.Error` on Windows asks `FormatMessage` for US English, so its lines
/// read the same on every install; these run on the Windows lanes.
#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;

    /// WSAECONNREFUSED in en-US, whatever the runner's display language.
    #[test]
    fn format_message_asks_for_us_english() {
        assert_eq!(
            format_message(10061, EN_US).as_deref(),
            Some("No connection could be made because the target machine actively refused it.")
        );
    }

    /// A code the system has no message for reads as Go's `winapi error #N`.
    #[test]
    fn unknown_codes_read_like_go() {
        let code = 0x2000_0001; // customer bit set: never a system message
        assert_eq!(format_message(code as u32, EN_US), None);
        assert_eq!(
            os_message(&io::Error::from_raw_os_error(code)),
            format!("winapi error #{code}")
        );
    }
}
