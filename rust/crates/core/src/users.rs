//! `--auth` / `--authfile` parsing and address matching (port of
//! `share/settings/user.go` and `users.go`).

/// Port of Go's `ParseAuth`: split at the first `:`; with no `:` both are empty.
pub fn parse_auth(auth: &str) -> (String, String) {
    match auth.split_once(':') {
        Some((user, pass)) => (user.to_owned(), pass.to_owned()),
        None => (String::new(), String::new()),
    }
}

use regex::Regex;
use std::collections::BTreeMap;

/// A compiled address pattern. The empty source (from `""` or `"*"`) matches anything.
#[derive(Debug, Clone)]
pub struct AddrPattern {
    source: String,
    regex: Regex,
}

/// Rewrite a Go (RE2) pattern into an equivalent Rust `regex` pattern.
///
/// Differences handled: `\d \w \s \b` (and negations) are ASCII-only in Go but
/// Unicode in Rust; `\Q..\E` is unsupported in Rust; Go rejects repeat counts
/// above 1000. Returns `None` for a pattern Go would reject.
fn translate_go_pattern(pattern: &str) -> Option<String> {
    const DIGIT: &str = "0-9";
    const WORD: &str = "0-9A-Za-z_";
    const SPACE: &str = r"\t\n\f\r ";
    let mut out = String::with_capacity(pattern.len());
    let mut chars = pattern.chars().peekable();
    let mut in_class = false;
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                let Some(esc) = chars.next() else {
                    out.push('\\');
                    break;
                };
                let set = match esc.to_ascii_lowercase() {
                    'd' => Some(DIGIT),
                    'w' => Some(WORD),
                    's' => Some(SPACE),
                    _ => None,
                };
                match (esc, set) {
                    (_, Some(set)) => {
                        let negated = esc.is_ascii_uppercase();
                        match (in_class, negated) {
                            (true, false) => out.push_str(set),
                            (true, true) => out.push_str(&format!("[^{set}]")),
                            (false, false) => out.push_str(&format!("[{set}]")),
                            (false, true) => out.push_str(&format!("[^{set}]")),
                        }
                    }
                    ('b' | 'B', None) if !in_class => {
                        out.push_str(if esc == 'b' { r"(?-u:\b)" } else { r"(?-u:\B)" });
                    }
                    ('Q', None) => {
                        let mut literal = String::new();
                        while let Some(l) = chars.next() {
                            if l == '\\' && chars.peek() == Some(&'E') {
                                chars.next();
                                break;
                            }
                            literal.push(l);
                        }
                        out.push_str(&regex::escape(&literal));
                    }
                    _ => {
                        out.push('\\');
                        out.push(esc);
                    }
                }
            }
            '[' if in_class => {
                if chars.peek() == Some(&':') {
                    // POSIX class such as [:alpha:] inside a bracket expression.
                    out.push_str("[:");
                    chars.next();
                    for p in chars.by_ref() {
                        out.push(p);
                        if p == ']' {
                            break;
                        }
                    }
                } else {
                    out.push_str(r"\[");
                }
            }
            '[' => {
                in_class = true;
                out.push('[');
                if chars.peek() == Some(&'^') {
                    out.push(chars.next()?);
                }
                if chars.peek() == Some(&']') {
                    out.push_str(r"\]");
                    chars.next();
                }
            }
            ']' if in_class => {
                in_class = false;
                out.push(']');
            }
            '{' if !in_class => {
                let rest: String = chars.clone().take_while(|&r| r != '}').collect();
                let is_repeat = !rest.is_empty()
                    && rest.chars().all(|r| r.is_ascii_digit() || r == ',')
                    && chars.clone().nth(rest.chars().count()) == Some('}');
                if is_repeat
                    && rest
                        .split(',')
                        .any(|n| n.parse::<u64>().is_ok_and(|n| n > 1000))
                {
                    return None;
                }
                out.push('{');
            }
            _ => out.push(c),
        }
    }
    Some(out)
}

impl AddrPattern {
    fn new(source: String) -> Result<Self, AuthfileError> {
        let translated = translate_go_pattern(&source).ok_or(AuthfileError::InvalidAddressRegex)?;
        let regex = Regex::new(&translated).map_err(|_| AuthfileError::InvalidAddressRegex)?;
        Ok(Self { source, regex })
    }

    /// The regex source (`""` for the match-anything wildcards).
    pub fn source(&self) -> &str {
        &self.source
    }

    /// Unanchored search, like Go's `MatchString`.
    pub fn is_match(&self, addr: &str) -> bool {
        self.regex.is_match(addr)
    }
}

impl PartialEq for AddrPattern {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
    }
}

impl Eq for AddrPattern {}

/// A user from an authfile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub name: String,
    pub pass: String,
    /// Address regex sources in file order; `*` and `` become `` (match anything).
    pub addrs: Vec<AddrPattern>,
}

impl User {
    /// Port of Go's `User.HasAccess`: true if any address pattern matches
    /// anywhere in `addr` (unanchored unless the pattern uses `^`/`$`).
    pub fn has_access(&self, addr: &str) -> bool {
        self.addrs.iter().any(|pattern| pattern.is_match(addr))
    }
}

/// Errors from [`parse_authfile`]; `Display` is Go's exact message
/// (`Invalid JSON: ` prefix followed by implementation-specific detail).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthfileError {
    /// The file is not a JSON object of `"user:pass": [regex...]`; holds the detail.
    InvalidJson(String),
    /// A key has an empty user (no `:`, or nothing before it).
    InvalidUserPass,
    /// An address pattern failed to compile.
    InvalidAddressRegex,
}

impl std::fmt::Display for AuthfileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidJson(detail) => write!(f, "Invalid JSON: {detail}"),
            Self::InvalidUserPass => f.write_str("Invalid user:pass string"),
            Self::InvalidAddressRegex => f.write_str("Invalid address regex"),
        }
    }
}

impl std::error::Error for AuthfileError {}

/// Parse the content of an `--authfile`. Users are returned sorted by name
/// (Go iterates a map, so cross-user order is unspecified).
pub fn parse_authfile(content: &str) -> Result<Vec<User>, AuthfileError> {
    // Go decodes JSON null as an empty map / nil slice / "" string element.
    let raw: Option<BTreeMap<String, Option<Vec<Option<String>>>>> =
        serde_json::from_str(content).map_err(|e| AuthfileError::InvalidJson(e.to_string()))?;
    raw.unwrap_or_default()
        .into_iter()
        .map(|(auth, remotes)| {
            let (name, pass) = parse_auth(&auth);
            if name.is_empty() {
                return Err(AuthfileError::InvalidUserPass);
            }
            let addrs = remotes
                .unwrap_or_default()
                .into_iter()
                .map(|r| match r.unwrap_or_default() {
                    r if r == "*" => AddrPattern::new(String::new()),
                    r => AddrPattern::new(r),
                })
                .collect::<Result<_, _>>()?;
            Ok(User { name, pass, addrs })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Deserialize)]
    struct Fixture {
        schema: String,
        parse_auth: Vec<ParseAuthCase>,
        authfiles: Vec<AuthfileCase>,
    }

    #[derive(Deserialize)]
    struct AuthfileCase {
        name: String,
        file: String,
        users: Option<Vec<FixtureUser>>,
        #[serde(default)]
        access: Vec<AccessCheck>,
        error: Option<String>,
        error_prefix: Option<String>,
    }

    #[derive(Deserialize)]
    struct AccessCheck {
        user: String,
        addr: String,
        allowed: bool,
    }

    #[derive(Deserialize)]
    struct FixtureUser {
        name: String,
        pass: String,
        addrs: Vec<String>,
    }

    #[derive(Deserialize)]
    struct ParseAuthCase {
        input: String,
        user: String,
        pass: String,
    }

    fn fixture() -> Fixture {
        let f: Fixture = serde_json::from_str(include_str!("../../../../fixtures/users.json"))
            .expect("users.json parses");
        assert_eq!(f.schema, "chisel-rs/users/v1");
        f
    }

    #[test]
    fn parse_auth_matches_fixture() {
        for c in fixture().parse_auth {
            assert_eq!(
                parse_auth(&c.input),
                (c.user.clone(), c.pass.clone()),
                "input {:?}",
                c.input
            );
        }
    }

    #[test]
    fn parse_authfile_matches_fixture() {
        for c in fixture().authfiles {
            let got = parse_authfile(&c.file);
            match (c.users, c.error, c.error_prefix) {
                (Some(users), None, None) => {
                    let parsed = got.clone().unwrap();
                    for a in &c.access {
                        let user = parsed.iter().find(|u| u.name == a.user).unwrap();
                        assert_eq!(
                            user.has_access(&a.addr),
                            a.allowed,
                            "case {}: user {} addr {:?}",
                            c.name,
                            a.user,
                            a.addr
                        );
                    }
                    let want: Vec<User> = users
                        .into_iter()
                        .map(|u| User {
                            name: u.name,
                            pass: u.pass,
                            addrs: u
                                .addrs
                                .into_iter()
                                .map(|a| AddrPattern::new(a).unwrap())
                                .collect(),
                        })
                        .collect();
                    assert_eq!(got, Ok(want), "case {}", c.name);
                }
                (None, Some(msg), None) => {
                    assert_eq!(got.unwrap_err().to_string(), msg, "case {}", c.name)
                }
                (None, None, Some(prefix)) => {
                    let msg = got.unwrap_err().to_string();
                    assert!(msg.starts_with(&prefix), "case {}: {msg}", c.name);
                }
                _ => panic!("case {}: malformed fixture", c.name),
            }
        }
    }

    // Go quirks, checked against encoding/json + regexp with a scratch program.
    fn addr_sources(content: &str) -> Vec<Vec<String>> {
        parse_authfile(content)
            .unwrap()
            .iter()
            .map(|u| u.addrs.iter().map(|a| a.source().to_owned()).collect())
            .collect()
    }

    #[test]
    fn null_array_element_is_allow_all() {
        // Go decodes a JSON null inside []string as "".
        assert_eq!(addr_sources(r#"{"u:p": ["^a$", null]}"#), [["^a$", ""]]);
    }

    #[test]
    fn top_level_null_is_no_users() {
        // Go unmarshals `null` into a map as a no-op.
        assert_eq!(parse_authfile("null"), Ok(vec![]));
    }

    #[test]
    fn duplicate_keys_last_wins() {
        assert_eq!(addr_sources(r#"{"u:p": ["a"], "u:p": ["b"]}"#), [["b"]]);
    }

    // Go RE2 semantics that differ from the Rust regex crate's defaults
    // (expected values verified with Go's regexp package).
    fn matches(pattern: &str, addr: &str) -> bool {
        let file = serde_json::json!({ "u:p": [pattern] }).to_string();
        parse_authfile(&file).unwrap()[0].has_access(addr)
    }

    #[test]
    fn perl_classes_are_ascii_only() {
        assert!(!matches(r"\d", "\u{663}"));
        assert!(matches(r"\D", "\u{663}"));
        assert!(!matches(r"\w", "é"));
        assert!(matches(r"\W", "é"));
        assert!(!matches(r"[\d]", "\u{663}"));
        assert!(!matches(r"\s", "\u{b}")); // \v is not whitespace in RE2
        assert!(matches(r"\s", "\t"));
        assert!(matches(r"^\w+:\d+$", "host_1:80"));
    }

    #[test]
    fn word_boundary_is_ascii() {
        assert!(matches(r"\bfoo", "éfoo"));
    }

    #[test]
    fn quote_meta_sequences() {
        assert!(matches(r"\Qa.b\E", "a.b"));
        assert!(!matches(r"\Qa.b\E", "axb"));
    }

    #[test]
    fn repeat_count_over_1000_is_rejected() {
        let file = r#"{"u:p": ["a{1001}"]}"#;
        assert_eq!(
            parse_authfile(file),
            Err(AuthfileError::InvalidAddressRegex)
        );
        assert!(matches("^a{1000}$", &"a".repeat(1000)));
    }
}
