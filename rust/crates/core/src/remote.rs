//! Remote string parsing, a port of `share/settings/remote.go`.

/// Splits a trailing `/tcp` or `/udp` (case-insensitive) off `s`.
///
/// Port of Go's `L4Proto`. The returned protocol is lowercased, and empty when there is
/// no suffix.
pub fn l4_proto(s: &str) -> (String, String) {
    let b = s.as_bytes();
    if b.len() >= 4 && b[b.len() - 4] == b'/' {
        let proto = &b[b.len() - 3..];
        if proto.eq_ignore_ascii_case(b"tcp") || proto.eq_ignore_ascii_case(b"udp") {
            let head = &s[..s.len() - 4];
            return (head.to_lowercase(), s[s.len() - 3..].to_lowercase());
        }
    }
    (s.to_string(), String::new())
}
