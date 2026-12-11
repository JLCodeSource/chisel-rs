//! The QUIC data path's shared pieces (decision 0008 and its amendment 1): the `quic`
//! capability, the `quic-endpoint` reply, the single-use session-bound token store and the
//! attach-stream codec. Pure data and rules: the quinn side lives in `chisel-tunnel`.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::extensions::Capability;

/// The `quic` extension (0008 §1): version 1, with a wire name of its own.
pub const CAPABILITY: Capability = Capability {
    name: "quic",
    versions: &[1],
    wire_names: true,
};

/// The request that asks the peer for its QUIC endpoint (0008 §3), before its `@<domain>`.
pub const ENDPOINT: &str = "quic-endpoint";

/// What a client puts in its [`ENDPOINT`] request to say it serves the streams and flows the
/// server opens (reverse remotes). Without it the server opens none, so a client that never
/// accepts them is never left waiting.
pub const SERVES_STREAMS: &[u8] = b"serves-streams";

/// The ALPN of the QUIC connection (0008 §2).
pub const ALPN: &[u8] = b"chisel-rs/1";

/// The token's size in bytes.
pub const TOKEN_LEN: usize = 32;

/// How long a token stays valid (0008 §3).
pub const TOKEN_LIFETIME: Duration = Duration::from_secs(30);

/// How long a connection may take to attach after its handshake (0008 §4).
pub const ATTACH_DEADLINE: Duration = Duration::from_secs(5);

/// The attach stream's first byte: the codec version (amendment 1, A6).
pub const ATTACH_VERSION: u8 = 1;

/// The attach stream's second byte: attach to this session (A6 reserves the others).
pub const PURPOSE_SESSION: u8 = 0;

/// The server's one-byte answer on the attach stream (A6 reserves further codes).
pub const STATUS_ATTACHED: u8 = 0;
/// The attach was refused: a wrong, used, expired or malformed token.
pub const STATUS_REFUSED: u8 = 1;
/// The session already has a QUIC connection.
pub const STATUS_BUSY: u8 = 2;

/// The reply to `quic-endpoint@<domain>` (0008 §3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Endpoint {
    /// `host:port`, or `:port` for the host the requester used to reach the offerer.
    #[serde(rename = "Addr")]
    pub addr: String,
    /// The SHA-256 of the DER certificate the listener presents, 64 lowercase hex digits.
    #[serde(rename = "CertSha256")]
    pub cert_sha256: String,
    /// The single-use token, base64url without padding.
    #[serde(rename = "Token")]
    pub token: String,
    /// Seconds the token stays valid.
    #[serde(rename = "Expires")]
    pub expires: u64,
}

impl Endpoint {
    /// The JSON reply.
    pub fn encode(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("an endpoint serialises")
    }

    /// Reads a reply, checking the hash and the token are well formed.
    pub fn decode(payload: &[u8]) -> Result<Endpoint, String> {
        let endpoint: Endpoint =
            serde_json::from_slice(payload).map_err(|e| format!("endpoint: {e}"))?;
        let hash = &endpoint.cert_sha256;
        if hash.len() != 64 || !hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err("endpoint: CertSha256 is not 64 lowercase hex digits".into());
        }
        if endpoint.addr.is_empty() {
            return Err("endpoint: no Addr".into());
        }
        endpoint.token_bytes()?;
        Ok(endpoint)
    }

    /// The token's bytes.
    pub fn token_bytes(&self) -> Result<[u8; TOKEN_LEN], String> {
        URL_SAFE_NO_PAD
            .decode(&self.token)
            .ok()
            .and_then(|bytes| <[u8; TOKEN_LEN]>::try_from(bytes).ok())
            .ok_or_else(|| format!("endpoint: Token is not {TOKEN_LEN} base64url bytes"))
    }

    /// The address to connect to: `:port` takes the host the requester dialled.
    pub fn resolve(&self, dialled_host: &str) -> String {
        match self.addr.strip_prefix(':') {
            Some(port) if dialled_host.contains(':') => format!("[{dialled_host}]:{port}"),
            Some(port) => format!("{dialled_host}:{port}"),
            None => self.addr.clone(),
        }
    }
}

/// The token as it travels in the reply: base64url, no padding.
pub fn encode_token(token: &[u8; TOKEN_LEN]) -> String {
    URL_SAFE_NO_PAD.encode(token)
}

/// The SHA-256 of a DER certificate as lowercase hex.
pub fn cert_sha256(der: &[u8]) -> String {
    Sha256::digest(der)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Why a token was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// Never issued, or already used or replaced.
    Unknown,
    /// Issued, but too long ago.
    Expired,
}

/// The tokens an offerer has issued: single use, expiring, one outstanding per session.
#[derive(Debug)]
pub struct TokenStore {
    lifetime: Duration,
    tokens: HashMap<[u8; TOKEN_LEN], (u32, Instant)>,
}

impl TokenStore {
    /// A store whose tokens live `lifetime`.
    pub fn new(lifetime: Duration) -> TokenStore {
        TokenStore {
            lifetime,
            tokens: HashMap::new(),
        }
    }

    /// A fresh token for `session`, replacing any it still holds.
    pub fn issue(&mut self, session: u32, now: Instant) -> [u8; TOKEN_LEN] {
        self.forget(session);
        self.tokens
            .retain(|_, (_, at)| now.duration_since(*at) < self.lifetime);
        let mut token = [0u8; TOKEN_LEN];
        getrandom::fill(&mut token).expect("the system has randomness");
        self.tokens.insert(token, (session, now));
        token
    }

    /// Uses `token`: the session it was issued for, once.
    pub fn redeem(&mut self, token: &[u8], now: Instant) -> Result<u32, Refusal> {
        let token = <[u8; TOKEN_LEN]>::try_from(token).map_err(|_| Refusal::Unknown)?;
        let (session, issued) = self.tokens.remove(&token).ok_or(Refusal::Unknown)?;
        if now.duration_since(issued) >= self.lifetime {
            return Err(Refusal::Expired);
        }
        Ok(session)
    }

    /// Forgets what `session` was issued, when it ends.
    pub fn forget(&mut self, session: u32) {
        self.tokens.retain(|_, (s, _)| *s != session);
    }
}

/// The attach stream's opening bytes: version, purpose, token.
pub fn encode_attach(token: &[u8; TOKEN_LEN]) -> [u8; 2 + TOKEN_LEN] {
    let mut bytes = [0u8; 2 + TOKEN_LEN];
    bytes[0] = ATTACH_VERSION;
    bytes[1] = PURPOSE_SESSION;
    bytes[2..].copy_from_slice(token);
    bytes
}

/// The token in an attach stream's opening bytes.
pub fn decode_attach(bytes: &[u8]) -> Result<[u8; TOKEN_LEN], String> {
    let [version, purpose, token @ ..] = bytes else {
        return Err("attach: too short".into());
    };
    if *version != ATTACH_VERSION {
        return Err(format!("attach: unknown version {version}"));
    }
    if *purpose != PURPOSE_SESSION {
        return Err(format!("attach: unknown purpose {purpose}"));
    }
    <[u8; TOKEN_LEN]>::try_from(token).map_err(|_| "attach: bad token length".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: u64) -> Instant {
        static T0: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        *T0.get_or_init(Instant::now) + Duration::from_secs(s)
    }

    #[test]
    fn the_capability_is_version_1_with_wire_names() {
        assert_eq!(CAPABILITY.name, "quic");
        assert_eq!(CAPABILITY.versions, &[1]);
        const { assert!(CAPABILITY.wire_names) };
        assert_eq!(
            crate::vpn::wire_name(ENDPOINT, "example.org"),
            "quic-endpoint@example.org"
        );
    }

    #[test]
    fn a_token_is_single_use() {
        let mut store = TokenStore::new(TOKEN_LIFETIME);
        let token = store.issue(7, at(0));
        assert_eq!(store.redeem(&token, at(1)), Ok(7));
        assert_eq!(store.redeem(&token, at(2)), Err(Refusal::Unknown));
    }

    #[test]
    fn a_token_expires() {
        let mut store = TokenStore::new(Duration::from_secs(30));
        let token = store.issue(1, at(0));
        assert_eq!(store.redeem(&token, at(31)), Err(Refusal::Expired));
        let token = store.issue(1, at(100));
        assert_eq!(store.redeem(&token, at(129)), Ok(1));
    }

    #[test]
    fn a_session_has_one_outstanding_token() {
        let mut store = TokenStore::new(TOKEN_LIFETIME);
        let first = store.issue(3, at(0));
        let second = store.issue(3, at(1));
        assert_ne!(first, second);
        assert_eq!(store.redeem(&first, at(2)), Err(Refusal::Unknown));
        assert_eq!(store.redeem(&second, at(2)), Ok(3));
    }

    #[test]
    fn tokens_are_bound_to_their_session_and_unguessable() {
        let mut store = TokenStore::new(TOKEN_LIFETIME);
        let a = store.issue(1, at(0));
        let b = store.issue(2, at(0));
        assert_ne!(a, b);
        assert_eq!(store.redeem(&b, at(1)), Ok(2));
        assert_eq!(store.redeem(&a, at(1)), Ok(1));
        assert_eq!(store.redeem(&[0; TOKEN_LEN], at(1)), Err(Refusal::Unknown));
        assert_eq!(store.redeem(b"short", at(1)), Err(Refusal::Unknown));
    }

    #[test]
    fn a_session_that_ends_forgets_its_token() {
        let mut store = TokenStore::new(TOKEN_LIFETIME);
        let token = store.issue(9, at(0));
        store.forget(9);
        assert_eq!(store.redeem(&token, at(1)), Err(Refusal::Unknown));
    }

    #[test]
    fn the_endpoint_reply_round_trips_with_go_style_keys() {
        let token = [7u8; TOKEN_LEN];
        let reply = Endpoint {
            addr: ":8080".into(),
            cert_sha256: "ab".repeat(32),
            token: encode_token(&token),
            expires: 30,
        };
        let json = String::from_utf8(reply.encode()).unwrap();
        assert!(json.contains(r#""Addr":":8080""#), "{json}");
        assert!(json.contains(r#""Expires":30"#), "{json}");
        let back = Endpoint::decode(json.as_bytes()).unwrap();
        assert_eq!(back, reply);
        assert_eq!(back.token_bytes().unwrap(), token);
    }

    #[test]
    fn a_malformed_endpoint_reply_is_refused() {
        let good = Endpoint {
            addr: ":1".into(),
            cert_sha256: "00".repeat(32),
            token: encode_token(&[1; TOKEN_LEN]),
            expires: 30,
        };
        let with = |f: &dyn Fn(&mut Endpoint)| {
            let mut e = good.clone();
            f(&mut e);
            Endpoint::decode(&e.encode())
        };
        assert!(with(&|_| {}).is_ok());
        assert!(with(&|e| e.cert_sha256 = "zz".repeat(32)).is_err());
        assert!(with(&|e| e.cert_sha256 = "ab".repeat(31)).is_err());
        assert!(with(&|e| e.token = "short".into()).is_err());
        assert!(with(&|e| e.addr = String::new()).is_err());
        assert!(Endpoint::decode(b"not json").is_err());
    }

    #[test]
    fn an_unset_host_takes_the_host_the_requester_dialled() {
        let mut e = Endpoint {
            addr: ":8443".into(),
            cert_sha256: String::new(),
            token: String::new(),
            expires: 0,
        };
        assert_eq!(e.resolve("example.org"), "example.org:8443");
        assert_eq!(e.resolve("::1"), "[::1]:8443");
        e.addr = "203.0.113.7:443".into();
        assert_eq!(e.resolve("example.org"), "203.0.113.7:443");
    }

    #[test]
    fn the_certificate_hash_is_lowercase_hex_sha256() {
        assert_eq!(
            cert_sha256(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn the_attach_bytes_are_version_purpose_token() {
        let token = [9u8; TOKEN_LEN];
        let bytes = encode_attach(&token);
        assert_eq!(&bytes[..2], &[ATTACH_VERSION, PURPOSE_SESSION]);
        assert_eq!(decode_attach(&bytes).unwrap(), token);
        let mut other_purpose = bytes;
        other_purpose[1] = 1;
        assert!(decode_attach(&other_purpose).is_err());
        let mut other_version = bytes;
        other_version[0] = 2;
        assert!(decode_attach(&other_version).is_err());
        assert!(decode_attach(&bytes[..10]).is_err());
    }
}
