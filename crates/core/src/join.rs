//! Invite and join (decision 0015 §16): a new box enrols its public key with a one-line token.
//! chisel-rs only, off unless the server runs with `--invites`.

use std::time::Duration;

use serde::{Deserialize, Serialize};

/// The SSH user a joining node signs in as, with the token's secret as the password. With
/// `--invites` it is the invite check's alone.
pub const JOIN_USER: &str = "chisel-join";
/// The global request of an enrolment session, before the operator's domain.
pub const REQUEST: &str = "fleet-join";
/// What every token starts with.
pub const TOKEN_PREFIX: &str = "chisel-join-1:";
/// How long an invite lives unless `--ttl` says otherwise.
pub const DEFAULT_TTL: Duration = Duration::from_secs(15 * 60);
/// The longest `--ttl` accepted.
pub const MAX_TTL: Duration = Duration::from_secs(24 * 60 * 60);

/// What `chisel join` is given: where the server is, how to know it, and the one secret.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Token {
    pub url: String,
    pub fingerprint: String,
    pub domain: String,
    pub secret: String,
}

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Token")
            .field("url", &self.url)
            .field("fingerprint", &self.fingerprint)
            .field("domain", &self.domain)
            .finish_non_exhaustive()
    }
}

impl Token {
    pub fn encode(&self) -> String {
        unimplemented!()
    }

    pub fn parse(_text: &str) -> Result<Token, String> {
        unimplemented!()
    }
}

/// One `--reach NAME:NET` grant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reach {
    pub from: String,
    pub to: String,
}

/// What an invite grants; empty grants nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grants {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remotes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub offer: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reach: Vec<Reach>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allow: Vec<String>,
}

/// The invites file of a server (`--invites`): the pending invites, each stored as the hash of
/// its secret.
#[derive(Debug, Clone)]
pub struct Invites {
    path: String,
}

impl Invites {
    pub fn new(path: impl Into<String>) -> Invites {
        Invites { path: path.into() }
    }

    /// A new invite for the identity `name`, replacing a pending one of that name; returns its
    /// secret, which is stored nowhere.
    pub fn add(
        &self,
        _name: &str,
        _grants: &Grants,
        _ttl: Duration,
        _now: u64,
    ) -> Result<String, String> {
        unimplemented!()
    }

    /// Drops the pending invite of `name`; whether there was one.
    pub fn revoke(&self, _name: &str) -> Result<bool, String> {
        unimplemented!()
    }

    /// Whether `secret` opens a pending invite now; it stays pending.
    pub fn check(&self, _secret: &str, _now: u64) -> Result<String, String> {
        unimplemented!()
    }

    /// Consumes the invite of `secret` if `apply` succeeds on it, so a refused request can be
    /// put right and sent again.
    pub fn redeem<T>(
        &self,
        _secret: &str,
        _now: u64,
        _apply: impl FnOnce(&str, &Grants) -> Result<T, String>,
    ) -> Result<(String, T), String> {
        unimplemented!()
    }
}

/// The identities file `content` with the identity `name` added, holding `key` and `grants`.
/// The result is checked to load; an existing name is refused.
pub fn add_identity(
    _content: &str,
    _name: &str,
    _key: &str,
    _grants: &Grants,
) -> Result<String, String> {
    unimplemented!()
}

/// A new unencrypted ed25519 key in the OpenSSH format `--identity` reads.
pub fn new_client_key(_comment: &str) -> Result<String, String> {
    unimplemented!()
}

/// The one-line public key of an OpenSSH private key: all that ever leaves the node.
pub fn public_line(_private: &str) -> Result<String, String> {
    unimplemented!()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identities::parse_identities;

    const MINUTE: Duration = Duration::from_secs(60);

    fn dir(name: &str) -> String {
        let dir = std::env::temp_dir().join(format!("chisel-join-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("invites.json").to_str().unwrap().to_owned()
    }

    fn token() -> Token {
        Token {
            url: "https://chisel.example.com".into(),
            fingerprint: "abc=".into(),
            domain: "chisel.example.com".into(),
            secret: "s3cret".into(),
        }
    }

    #[test]
    fn a_token_survives_a_round_trip_and_hides_its_secret() {
        let text = token().encode();
        assert!(text.starts_with(TOKEN_PREFIX), "{text}");
        assert!(!text.contains(char::is_whitespace));
        assert_eq!(Token::parse(&format!("  {text}\n")).unwrap(), token());
        assert!(!format!("{:?}", token()).contains("s3cret"));
        for bad in ["", "hello", "chisel-join-1:!!!", "chisel-join-1:e30"] {
            assert!(Token::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn an_invite_is_single_use_expires_and_is_stored_hashed() {
        let path = dir("single");
        let invites = Invites::new(&path);
        let secret = invites.add("gw", &Grants::default(), MINUTE, 1000).unwrap();
        assert!(secret.len() >= 40, "{secret}");
        assert!(!std::fs::read_to_string(&path).unwrap().contains(&secret));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert_eq!(invites.check(&secret, 1059).unwrap(), "gw");
        assert!(invites.check(&secret, 1060).unwrap_err().contains("expired"));
        assert!(invites.check("wrong", 1000).is_err());

        let refused = invites.redeem(&secret, 1000, |_, _| Err::<(), _>("no".into()));
        assert_eq!(refused.unwrap_err(), "no");
        let (name, got) = invites.redeem(&secret, 1000, |_, _| Ok(7)).unwrap();
        assert_eq!((name.as_str(), got), ("gw", 7));
        assert!(invites.redeem(&secret, 1000, |_, _| Ok(())).is_err());
        assert!(invites.check(&secret, 1000).is_err());
    }

    #[test]
    fn an_invite_can_be_replaced_or_revoked_and_its_life_is_bounded() {
        let invites = Invites::new(dir("revoke"));
        let first = invites.add("gw", &Grants::default(), MINUTE, 0).unwrap();
        let second = invites.add("gw", &Grants::default(), MINUTE, 0).unwrap();
        assert!(invites.check(&first, 0).is_err());
        assert!(invites.check(&second, 0).is_ok());
        assert!(invites.revoke("gw").unwrap());
        assert!(!invites.revoke("gw").unwrap());
        assert!(invites.check(&second, 0).is_err());
        let long = MAX_TTL + MINUTE;
        assert!(invites.add("gw", &Grants::default(), long, 0).is_err());
        assert!(invites.add("a:b", &Grants::default(), MINUTE, 0).is_err());
        let bad = Grants {
            offer: vec!["not-a-network".into()],
            ..Grants::default()
        };
        assert!(invites.add("gw", &bad, MINUTE, 0).is_err());
    }

    fn public_key() -> String {
        public_line(&new_client_key("gw@test").unwrap()).unwrap()
    }

    #[test]
    fn a_new_key_is_ed25519_and_only_its_public_line_is_public() {
        let private = new_client_key("gw@test").unwrap();
        assert!(private.starts_with("-----BEGIN OPENSSH PRIVATE KEY-----"));
        let public = public_line(&private).unwrap();
        assert!(public.starts_with("ssh-ed25519 "), "{public}");
        assert!(public.ends_with(" gw@test"), "{public}");
        assert_ne!(private, new_client_key("gw@test").unwrap());
    }

    #[test]
    fn joining_adds_exactly_the_invited_grants() {
        let none = add_identity("{}", "gw", &public_key(), &Grants::default()).unwrap();
        let ids = parse_identities(&none).unwrap();
        assert_eq!(ids.len(), 1);
        assert!(ids[0].remotes.is_empty() && ids[0].vpn.is_none() && ids[0].mappings.is_none());

        let grants = Grants {
            remotes: vec!["^127.0.0.1:22$".into()],
            offer: vec!["10.1.0.0/24".into()],
            reach: vec![Reach {
                from: "lab".into(),
                to: "10.2.0.0/24".into(),
            }],
            allow: vec!["10.3.0.0/24".into()],
        };
        let two = add_identity(&none, "box", &public_key(), &grants).unwrap();
        let ids = parse_identities(&two).unwrap();
        let added = ids.iter().find(|i| i.name == "box").unwrap();
        assert!(added.has_access("127.0.0.1:22"));
        let vpn = added.vpn.as_ref().unwrap();
        assert_eq!((vpn.offer.len(), vpn.reach.len(), vpn.allow.len()), (1, 1, 1));
        assert_eq!(ids.len(), 2);

        let again = add_identity(&two, "box", &public_key(), &Grants::default());
        assert!(again.unwrap_err().contains("already"));
        assert!(add_identity("{}", "gw", "ssh-ed25519 nonsense", &Grants::default()).is_err());
        assert!(add_identity("not json", "gw", &public_key(), &Grants::default()).is_err());
    }
}
