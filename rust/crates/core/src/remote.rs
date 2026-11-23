//! Remote string parsing, a port of `share/settings/remote.go`.

/// Splits a trailing `/tcp` or `/udp` (case-insensitive) off `s`.
///
/// Port of Go's `L4Proto`. The returned protocol is lowercased, and empty when there is
/// no suffix.
pub fn l4_proto(s: &str) -> (String, String) {
    let _ = s;
    (String::new(), String::new())
}
