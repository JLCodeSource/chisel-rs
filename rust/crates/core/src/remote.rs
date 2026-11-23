//! Remote string parsing, a port of `share/settings/remote.go`.

/// Splits a trailing `/tcp` or `/udp` (case-insensitive) off `s`.
///
/// Port of Go's `L4Proto`. The returned protocol is lowercased, and empty when there is
/// no suffix.
pub fn l4_proto(s: &str) -> (String, String) {
    if let Some(split) = s.len().checked_sub(4)
        && let Some((head, suffix)) = s.split_at_checked(split)
        && let Some(proto) = suffix.strip_prefix('/')
        && (proto.eq_ignore_ascii_case("tcp") || proto.eq_ignore_ascii_case("udp"))
    {
        return (head.to_lowercase(), proto.to_lowercase());
    }
    (s.to_string(), String::new())
}
