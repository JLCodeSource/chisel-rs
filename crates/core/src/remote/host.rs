//! The slice of Go's `net/url` host validation that `DecodeRemote` relies on.

/// Whether Go's `url.Parse("//" + s)` accepts `s` (Go's `isHost`).
///
/// Follows `net/url`: control bytes are rejected, the fragment, path, userinfo and host
/// are split out and each is checked the way Go unescapes it. Only validity is computed.
pub(super) fn is_host(s: &str) -> bool {
    // Go's `Parse` cuts the fragment first and rejects control bytes in the rest.
    let (url, fragment) = s.split_once('#').unwrap_or((s, ""));
    if url.bytes().any(|c| c < 0x20 || c == 0x7f) || !escapes_ok(fragment) {
        return false;
    }
    // The query is kept raw, so it is never validated.
    let rest = url.split_once('?').map_or(url, |(rest, _query)| rest);
    let (authority, path) = rest.find('/').map_or((rest, ""), |i| rest.split_at(i));
    if !escapes_ok(path) {
        return false;
    }
    let host = match authority.rsplit_once('@') {
        Some((userinfo, host)) => {
            if !valid_userinfo(userinfo) {
                return false;
            }
            host
        }
        None => authority,
    };
    valid_host(host)
}

fn hex(c: u8) -> Option<u8> {
    (c as char).to_digit(16).map(|d| d as u8)
}

/// Every `%` is followed by two hex digits (Go's `unescape` for non-host modes).
fn escapes_ok(s: &str) -> bool {
    let b = s.as_bytes();
    b.iter().enumerate().all(|(i, &c)| {
        c != b'%'
            || (b.get(i + 1).copied().and_then(hex).is_some()
                && b.get(i + 2).copied().and_then(hex).is_some())
    })
}

/// Go's `validUserinfo` followed by the `unescape` of the user and password.
fn valid_userinfo(s: &str) -> bool {
    s.bytes()
        .all(|c| c.is_ascii_alphanumeric() || b"-._:~!$&'()*+,;=%@".contains(&c))
        && escapes_ok(s)
}

/// Go's `validOptionalPort`: empty, or `:` followed by digits.
fn valid_optional_port(s: &str) -> bool {
    s.strip_prefix(':').map_or(s.is_empty(), |digits| {
        digits.bytes().all(|c| c.is_ascii_digit())
    })
}

/// Go's `parseHost`.
fn valid_host(host: &str) -> bool {
    // Go 1.27's `parseHost`: a '[' anywhere but at the start is an invalid IP-literal.
    if host.rfind('[').is_some_and(|i| i > 0) {
        return false;
    }
    if host.starts_with('[') {
        let Some(end) = host.rfind(']') else {
            return false;
        };
        if !valid_optional_port(&host[end + 1..]) {
            return false;
        }
        if !valid_ipv6_literal(&host[1..end]) {
            return false;
        }
        // An IPv6 zone follows "%25" and is unescaped with its own, looser rules.
        if let Some(zone) = host[..end].find("%25") {
            return host_escapes_ok(&host[..zone], false)
                && host_escapes_ok(&host[zone..end], true)
                && host_escapes_ok(&host[end..], false);
        }
    } else if let Some(colon) = host.rfind(':')
        && !valid_optional_port(&host[colon..])
    {
        return false;
    }
    host_escapes_ok(host, false)
}

/// Go 1.27's `parseHost` for the inside of `[…]`: an IPv6 address (`netip.ParseAddr`, IPv4
/// refused), optionally followed by a zone introduced by `%25` that must not be empty. The
/// address itself cannot contain escapes: Go only lets a host escape non-ASCII bytes, which no
/// IPv6 address has.
fn valid_ipv6_literal(inside: &str) -> bool {
    let (address, zone) = match inside.find("%25") {
        Some(i) => (&inside[..i], Some(&inside[i + 3..])),
        None => (inside, None),
    };
    !address.contains('%')
        && address.parse::<std::net::Ipv6Addr>().is_ok()
        && zone.is_none_or(|z| !z.is_empty())
}

/// Go's `unescape(s, encodeHost)` (or `encodeZone` when `zone`) validity: `%XX` escapes
/// must be well formed, and ASCII bytes must be host characters.
fn host_escapes_ok(s: &str, zone: bool) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => {
                let (Some(hi), Some(lo)) = (
                    b.get(i + 1).copied().and_then(hex),
                    b.get(i + 2).copied().and_then(hex),
                ) else {
                    return false;
                };
                let is_25 = (hi, lo) == (2, 5);
                if zone {
                    let v = hi << 4 | lo;
                    if !is_25 && v != b' ' && !host_char(v) {
                        return false;
                    }
                } else if hi < 8 && !is_25 {
                    // Only "%25" and non-ASCII bytes may be escaped in a host.
                    return false;
                }
                i += 3;
            }
            c => {
                if c < 0x80 && !host_char(c) {
                    return false;
                }
                i += 1;
            }
        }
    }
    true
}

/// The ASCII characters Go's `shouldEscape(c, encodeHost)` leaves alone.
fn host_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || b"-_.~!$&'()*+,;=:[]<>\"".contains(&c)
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
        // Go 1.27 also parses a bracketed host as an IPv6 address (netip.ParseAddr, not IPv4)
        // and refuses a '[' anywhere but at the start (net/url parseHost).
        ("[:.o:]", false),
        ("[abc]", false),
        ("[1.2.3.4]", false),
        ("[::g]", false),
        ("[:]", false),
        ("[::]", true),
        ("[a::b]", true),
        ("[FE80::1]", true),
        ("[fe80::01]", true),
        ("[fe80::00001]", false),
        ("[1::2::3]", false),
        ("[12345::]", false),
        ("[0:0:0:0:0:0:0:0]", true),
        ("[0:0:0:0:0:0:0:0:0]", false),
        ("[1:2:3:4:5:6:7::]", true),
        ("[::ffff:1.2.3.4]", true),
        ("[::ffff:01.2.3.4]", false),
        ("[::1.2.3.4]", true),
        ("[v1.x]", false),
        ("[fe80::1%25eth0]", true),
        ("[::1%25a]", true),
        ("[::1%2525]", true),
        ("[::1%25]", false),
        ("[1.2.3.4%25x]", false),
        ("[%3A%3A1]", false),
        ("u@[::1]", true),
        ("u@[abc]", false),
        ("[::1]%41", false),
        ("a[b", false),
        ("ab[", false),
        ("[::1]x[", false),
    ];

    #[test]
    fn matches_go_url_parse() {
        for &(input, want) in GO_URL_PARSE {
            assert_eq!(is_host(input), want, "is_host({input:?})");
        }
    }
}
