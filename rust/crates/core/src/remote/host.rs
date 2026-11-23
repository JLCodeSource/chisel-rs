//! The slice of Go's `net/url` host validation that `DecodeRemote` relies on.

/// Whether Go's `url.Parse("//" + s)` accepts `s` (Go's `isHost`). Only the host
/// validation is reproduced: control bytes, and invalid characters or percent-escapes.
pub(super) fn is_host(s: &str) -> bool {
    if s.bytes().any(|c| c < 0x20 || c == 0x7f) {
        return false;
    }
    // The authority ends at the first '/', '?' or '#'.
    let authority = s.split(['/', '?', '#']).next().unwrap_or_default();
    host_escapes_ok(authority)
}

/// Go's `unescape(s, encodeHost)` validity: `%XX` escapes must be well formed (and only
/// `%25` or a non-ASCII byte may be escaped), and ASCII bytes must be host characters.
fn host_escapes_ok(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => {
                let (Some(hi), Some(lo)) = (
                    b.get(i + 1).and_then(|&c| (c as char).to_digit(16)),
                    b.get(i + 2).and_then(|&c| (c as char).to_digit(16)),
                ) else {
                    return false;
                };
                if hi < 8 && (hi, lo) != (2, 5) {
                    return false;
                }
                i += 3;
            }
            c => {
                let allowed = c >= 0x80
                    || c.is_ascii_alphanumeric()
                    || b"-_.~!$&'()*+,;=:[]<>\"".contains(&c);
                if !allowed {
                    return false;
                }
                i += 1;
            }
        }
    }
    true
}
