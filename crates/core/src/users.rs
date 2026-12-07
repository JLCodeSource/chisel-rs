//! `--auth` / `--authfile` parsing and address matching (port of
//! `share/settings/user.go` and `users.go`).

/// Port of Go's `ParseAuth`: split at the first `:`; with no `:` both are empty.
pub fn parse_auth(auth: &str) -> (String, String) {
    match auth.split_once(':') {
        Some((user, pass)) => (user.to_owned(), pass.to_owned()),
        None => (String::new(), String::new()),
    }
}

use crate::go_regex;
use regex::Regex;
use std::collections::BTreeMap;

/// A compiled address pattern. The empty source (from `""` or `"*"`) matches anything.
#[derive(Debug, Clone)]
pub struct AddrPattern {
    source: String,
    regex: Regex,
}

impl AddrPattern {
    /// Compile a Go regex source (`""` matches anything; `*` is not special here).
    pub fn new(source: String) -> Result<Self, AuthfileError> {
        let translated = go_regex::translate(&source).ok_or(AuthfileError::InvalidAddressRegex)?;
        let regex = Regex::new(&translated).map_err(|_| AuthfileError::InvalidAddressRegex)?;
        Ok(Self { source, regex })
    }

    /// An authfile value: `*` is the match-anything wildcard, like `""`; anything else is a
    /// Go regex source.
    pub fn from_remote(remote: String) -> Result<Self, AuthfileError> {
        if remote == "*" {
            Self::new(String::new())
        } else {
            Self::new(remote)
        }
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
#[derive(Clone, PartialEq, Eq)]
pub struct User {
    pub name: String,
    pub pass: String,
    /// Address regex sources in file order; `*` and `` become `` (match anything).
    pub addrs: Vec<AddrPattern>,
}

impl std::fmt::Debug for User {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("User")
            .field("name", &self.name)
            .field("pass", &crate::redact::Secret(&self.pass))
            .field("addrs", &self.addrs)
            .finish()
    }
}

impl User {
    /// The `--auth` user: allowed to reach every address (Go's `UserAllowAll`).
    pub fn allow_all(name: &str, pass: &str) -> User {
        User {
            name: name.to_owned(),
            pass: pass.to_owned(),
            addrs: vec![AddrPattern::new(String::new()).expect("the empty pattern compiles")],
        }
    }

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
                .map(|r| AddrPattern::from_remote(r.unwrap_or_default()))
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
        let f: Fixture = serde_json::from_str(include_str!("../../../fixtures/users.json"))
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
                    let parsed = got
                        .clone()
                        .unwrap_or_else(|e| panic!("case {}: {e}", c.name));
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
                    assert_eq!(
                        got.err()
                            .unwrap_or_else(|| panic!("case {}: accepted", c.name))
                            .to_string(),
                        msg,
                        "case {}",
                        c.name
                    )
                }
                (None, None, Some(prefix)) => {
                    let msg = got
                        .err()
                        .unwrap_or_else(|| panic!("case {}: accepted", c.name))
                        .to_string();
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
}

#[cfg(test)]
mod debug_tests {
    use super::*;

    /// A `{:?}` in somebody's log must not print a password (crs-wwxa.12).
    #[test]
    fn a_users_debug_text_holds_no_password() {
        let user = User::allow_all("alice", "MARK-user-pw");
        let text = format!("{user:?}");
        assert!(!text.contains("MARK-user-pw"), "{text}");
        assert!(text.contains("alice"), "{text}");
    }
}
