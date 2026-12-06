//! OS error text, the starting point for Go's errno wording.

use std::io;

/// `err`'s message without the ` (os error N)` Rust appends to an OS error: the OS's own
/// text, which Go prints with its own casing and syscall prefix.
pub fn os_message(err: &io::Error) -> String {
    #[cfg(windows)]
    if let Some(code) = err.raw_os_error() {
        return windows::message(code as u32);
    }
    let mut text = err.to_string();
    if let Some(at) = text.find(" (os error ") {
        text.truncate(at);
    }
    text
}

/// Go's `syscall.Errno.Error` on Windows (`syscall_windows.go`, `Errno.error`): the
/// system's message in US English, else in the default language, else `winapi error #N`,
/// with only the trailing CR/LF trimmed. Rust's own text uses the default language.
#[cfg(windows)]
#[allow(unsafe_code)] // FormatMessageW; docs/security/unsafe.md
mod windows {
    use windows_sys::Win32::System::Diagnostics::Debug::{
        FORMAT_MESSAGE_ARGUMENT_ARRAY, FORMAT_MESSAGE_FROM_SYSTEM, FORMAT_MESSAGE_IGNORE_INSERTS,
        FormatMessageW,
    };

    /// `langid(LANG_ENGLISH, SUBLANG_ENGLISH_US)`.
    pub(super) const EN_US: u32 = 0x01 << 10 | 0x09;

    pub(super) fn message(code: u32) -> String {
        format_message(code, EN_US)
            .or_else(|| format_message(code, 0))
            .unwrap_or_else(|| format!("winapi error #{code}"))
    }

    /// The system's text for `code` in language `lang`, as Go asks for it: a 300-unit
    /// buffer, no inserts. `None` when there is none (or it does not fit).
    pub(super) fn format_message(code: u32, lang: u32) -> Option<String> {
        let flags = FORMAT_MESSAGE_FROM_SYSTEM
            | FORMAT_MESSAGE_ARGUMENT_ARRAY
            | FORMAT_MESSAGE_IGNORE_INSERTS;
        let mut buf = [0u16; 300];
        // SAFETY: `buf` is writable for `buf.len()` UTF-16 units; no source or arguments.
        let n = unsafe {
            FormatMessageW(
                flags,
                std::ptr::null(),
                code,
                lang,
                buf.as_mut_ptr(),
                buf.len() as u32,
                std::ptr::null(),
            )
        } as usize;
        if n == 0 {
            return None;
        }
        let mut text = &buf[..n];
        while let Some((&last, rest)) = text.split_last() {
            if last != u16::from(b'\r') && last != u16::from(b'\n') {
                break;
            }
            text = rest;
        }
        Some(String::from_utf16_lossy(text))
    }
}

/// Go's text for `err` on this platform: the OS's message lower-cased at the start on POSIX
/// (Go's errno table is lower case; Rust's strerror text is capitalised), Windows' own
/// message as is. Text that did not come from the OS is kept whole.
pub fn go_errno_text(err: &io::Error) -> String {
    go_case(
        &os_message(err),
        err.raw_os_error().is_some(),
        cfg!(windows),
    )
}

/// [`go_errno_text`]'s casing, for callers that hold the message already: `os` says it came
/// from the OS, `windows` whether to word it as Windows Go does.
pub fn go_case(message: &str, os: bool, windows: bool) -> String {
    if !os || windows {
        return message.to_owned();
    }
    let mut chars = message.chars();
    chars
        .next()
        .map(|c| c.to_lowercase().chain(chars).collect())
        .unwrap_or_default()
}

/// The op Go's `os.Stat` names in the `*PathError` for `err` on this platform.
pub fn go_stat_op(err: &io::Error) -> &'static str {
    stat_op(err.kind() == io::ErrorKind::NotFound, cfg!(windows))
}

/// POSIX `stat`; on Windows (`os/stat_windows.go`) `GetFileAttributesEx` when the path
/// does not exist, else `CreateFile`, the call Go falls back on.
fn stat_op(not_found: bool, windows: bool) -> &'static str {
    match (windows, not_found) {
        (false, _) => "stat",
        (true, true) => "GetFileAttributesEx",
        (true, false) => "CreateFile",
    }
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
    use super::windows::{EN_US, format_message};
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

/// Go's casing of an OS error's text, checked for both platforms on every OS: POSIX Go's
/// errno table is lower case where Rust's strerror text is capitalised; Windows Go keeps
/// the system's own text. Text that did not come from the OS is never recased.
#[cfg(test)]
mod casing_tests {
    use super::*;

    #[test]
    fn os_text_is_cased_like_go_on_each_platform() {
        let reset = "An existing connection was forcibly closed by the remote host.";
        let cases = [
            (
                "Connection reset by peer",
                true,
                false,
                "connection reset by peer",
            ),
            (reset, true, true, reset),
            ("Boom", false, false, "Boom"),
            ("Boom", false, true, "Boom"),
        ];
        for (message, os, windows, want) in cases {
            assert_eq!(go_case(message, os, windows), want);
        }
    }

    /// The op Go's os.Stat names: POSIX `stat`; Windows `GetFileAttributesEx` for a path
    /// that does not exist, `CreateFile` for the calls it falls back on otherwise.
    #[test]
    fn stat_errors_name_gos_call_on_each_platform() {
        assert_eq!(stat_op(true, false), "stat");
        assert_eq!(stat_op(false, false), "stat");
        assert_eq!(stat_op(true, true), "GetFileAttributesEx");
        assert_eq!(stat_op(false, true), "CreateFile");
    }
}
