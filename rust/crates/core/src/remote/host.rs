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

#[cfg(test)]
mod tests {
    use super::is_host;

    /// `(input, accepted)`; every row was produced by `url.Parse("//" + input)` in Go 1.27.
    const GO_URL_PARSE: &[(&str, bool)] = &[
        ("bad host", false),
        ("host%zz", false),
        ("host%25", true),
        ("host%41", false),
        ("host%7f", false),
        ("ho/st", true),
        ("ho?st", true),
        ("ho#st", true),
        ("h\x01", false),
        ("h\x7f", false),
        ("ho\"st", true),
        ("h<i>", true),
        ("ho{st", false),
        ("ho|st", false),
        ("ho\\st", false),
        ("ho^st", false),
        ("ho`st", false),
        ("示例", true),
        ("h%e4", true),
        ("%", false),
        ("ho%2", false),
        ("ho%25st", true),
        ("ho%20st", false),
        ("h%00", false),
        ("bad host/x", false),
        // userinfo before the last '@'
        ("u@h", true),
        ("@h", true),
        ("a@b@c", true),
        ("u:p@h", true),
        ("u:p%41@h", true),
        ("u s@h", false),
        ("u%zz@h", false),
        ("u{@h", false),
        ("h@a b", false),
        // fragment and path escapes are validated; control bytes in the fragment are not
        ("ho#%zz", false),
        ("ho#\x01", true),
        ("ho/%zz", false),
        ("ho/%41", true),
        ("ho?%zz", true),
        // optional port
        ("ho:80", true),
        ("ho:", true),
        ("ho:x", false),
        // bracketed (IPv6) hosts and zones
        ("[::1]", true),
        ("[::1", false),
        ("[a b]", false),
        ("[::1]x", false),
        ("[::1]:80", true),
        ("[::1]:", true),
        ("[::1]:x", false),
        ("[::1%25en0]", true),
        ("[::1%en0]", false),
        ("[::1%25e%zz]", false),
        ("[::1%25a%20b]", true),
        ("[::1%25a%41]", true),
        ("[::1%25a%7f]", false),
        ("[fe80::1%25e n0]", false),
    ];

    #[test]
    fn matches_go_url_parse() {
        for &(input, want) in GO_URL_PARSE {
            assert_eq!(is_host(input), want, "is_host({input:?})");
        }
    }
}
