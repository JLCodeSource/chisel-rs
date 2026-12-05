//! `--header "Name: Value"` parsing (Go `setHeader`, `main.go`).

/// Canonical MIME header key as Go's `textproto.CanonicalMIMEHeaderKey`: each hyphen-separated
/// word is capitalised, the rest lower-cased.
pub fn canonical_key(key: &str) -> String {
    let mut out = String::with_capacity(key.len());
    let mut upper = true;
    for c in key.chars() {
        out.push(if upper {
            c.to_ascii_uppercase()
        } else {
            c.to_ascii_lowercase()
        });
        upper = c == '-';
    }
    out
}

/// Parses the repeatable `--header` values; a later header with the same name replaces an
/// earlier one (Go's `Header.Set`). Keeps first-seen order.
pub fn parse_headers(args: &[String]) -> Result<Vec<(String, String)>, String> {
    let mut headers: Vec<(String, String)> = Vec::new();
    for arg in args {
        let (key, value) = arg.split_once(':').ok_or_else(|| {
            format!(
                r#"Invalid header ({arg}). Should be in the format "HeaderName: HeaderContent""#
            )
        })?;
        set_header(&mut headers, key, value.trim());
    }
    Ok(headers)
}

/// Go's `--hostname` and `--sni` (main.go:341-347): a hostname becomes the `Host` header and
/// the TLS name, and `sni` overrides only the TLS name. Returns the TLS name ("" for none).
pub fn apply_hostname(
    headers: &mut Vec<(String, String)>,
    hostname: Option<&str>,
    sni: Option<&str>,
) -> String {
    let hostname = hostname.filter(|h| !h.is_empty());
    if let Some(host) = hostname {
        set_header(headers, "Host", host);
    }
    sni.filter(|s| !s.is_empty())
        .or(hostname)
        .unwrap_or_default()
        .to_owned()
}

/// Go's `Header.Set`: replaces any existing header of the same canonical name.
pub fn set_header(headers: &mut Vec<(String, String)>, key: &str, value: &str) {
    let key = canonical_key(key);
    match headers.iter_mut().find(|(k, _)| *k == key) {
        Some(slot) => slot.1 = value.to_string(),
        None => headers.push((key, value.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn keys_are_canonicalised_and_values_trimmed() {
        let h = parse_headers(&args(&["foo: Bar", "x-two:   spaced value  "])).unwrap();
        assert_eq!(
            h,
            [
                ("Foo".into(), "Bar".into()),
                ("X-Two".into(), "spaced value".into())
            ]
        );
    }

    #[test]
    fn value_may_contain_colons() {
        let h = parse_headers(&args(&["Origin: http://a:1"])).unwrap();
        assert_eq!(h[0].1, "http://a:1");
    }

    #[test]
    fn later_header_replaces_earlier() {
        let h = parse_headers(&args(&["A: 1", "a: 2"])).unwrap();
        assert_eq!(h, [("A".into(), "2".into())]);
    }

    #[test]
    fn missing_colon_is_go_error() {
        assert_eq!(
            parse_headers(&args(&["badheader"])).unwrap_err(),
            r#"Invalid header (badheader). Should be in the format "HeaderName: HeaderContent""#
        );
    }
}
