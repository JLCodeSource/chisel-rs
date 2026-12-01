//! Remote string parsing, a port of `share/settings/remote.go`.

mod host;

use host::is_host;
use serde::Deserialize;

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

/// A parsed remote, with defaults applied (port of Go's `settings.Remote`).
///
/// Serializes with Go's field names (`LocalHost`, `UDPSocks`, ...), as in the `config` request.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Remote {
    #[serde(deserialize_with = "null_as_default")]
    pub local_host: String,
    #[serde(deserialize_with = "null_as_default")]
    pub local_port: String,
    #[serde(deserialize_with = "null_as_default")]
    pub local_proto: String,
    #[serde(deserialize_with = "null_as_default")]
    pub remote_host: String,
    #[serde(deserialize_with = "null_as_default")]
    pub remote_port: String,
    #[serde(deserialize_with = "null_as_default")]
    pub remote_proto: String,
    #[serde(deserialize_with = "null_as_default")]
    pub socks: bool,
    #[serde(rename = "UDPSocks", deserialize_with = "null_as_default")]
    pub udpsocks: bool,
    #[serde(deserialize_with = "null_as_default")]
    pub reverse: bool,
    #[serde(deserialize_with = "null_as_default")]
    pub stdio: bool,
}

/// Go's `encoding/json` decodes `null` into the zero value; serde rejects it.
pub(crate) fn null_as_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// Why a remote string was rejected. `Display` is the exact Go error text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteError {
    Invalid,
    UdpSocksSharedPort,
    UdpSocksPortRange,
    UdpSocksOneInterface,
    MissingPorts,
    InvalidHost,
    CrossProtocol,
    SocksRequiresTcp,
    UdpSocksStdio,
    StdioReversed,
}

impl std::fmt::Display for RemoteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Invalid => "Invalid remote",
            Self::UdpSocksSharedPort => "udpsocks accepts one shared TCP and UDP port",
            Self::UdpSocksPortRange => "udpsocks port must be between 1 and 65535",
            Self::UdpSocksOneInterface => "udpsocks accepts one local interface",
            Self::MissingPorts => "Missing ports",
            Self::InvalidHost => "Invalid host",
            Self::CrossProtocol => "cross-protocol remotes are not supported yet",
            Self::SocksRequiresTcp => "SOCKS remotes require TCP; use udpsocks for UDP ASSOCIATE",
            Self::UdpSocksStdio => "udpsocks requires a TCP and UDP listener; stdio is unsupported",
            Self::StdioReversed => "stdio cannot be reversed",
        })
    }
}

impl std::error::Error for RemoteError {}

/// Mirrors Go's `regexp.MustCompile(`(\[[^\[\]]+\]|[^\[\]:]+):?`).FindAllStringSubmatch`,
/// returning capture group 1 of every match. Stray `[`, `]` and `:` are skipped silently.
fn tokenize(s: &str) -> Vec<&str> {
    let bytes = s.as_bytes();
    let mut parts = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let end = if bytes[i] == b'[' {
            // `[...]` with a non-empty body free of brackets.
            match bytes[i + 1..].iter().position(|&c| c == b'[' || c == b']') {
                Some(n) if n > 0 && bytes[i + 1 + n] == b']' => Some(i + n + 2),
                _ => None,
            }
        } else {
            None
        };
        let end = end.or_else(|| {
            let n = bytes[i..]
                .iter()
                .position(|&c| matches!(c, b'[' | b']' | b':'))
                .unwrap_or(bytes.len() - i);
            (n > 0).then_some(i + n)
        });
        match end {
            Some(end) => {
                parts.push(&s[i..end]);
                i = end;
                if bytes.get(i) == Some(&b':') {
                    i += 1;
                }
            }
            None => i += 1,
        }
    }
    parts
}

const REVERSE_PREFIX: &str = "R:";

fn is_port(s: &str) -> bool {
    matches!(s.parse::<i64>(), Ok(1..=65535))
}

/// Parses a remote string such as `R:3000:google.com:80` (port of Go's `DecodeRemote`).
pub fn decode_remote(s: &str) -> Result<Remote, RemoteError> {
    let (s, reverse) = match s.strip_prefix(REVERSE_PREFIX) {
        Some(rest) => (rest, true),
        None => (s, false),
    };
    let parts = tokenize(s);
    if parts.is_empty() || parts.len() >= 5 {
        return Err(RemoteError::Invalid);
    }
    let mut r = Remote {
        reverse,
        ..Remote::default()
    };
    // Parse from back to front so the remote side is set first and provides defaults.
    let last = parts.len() - 1;
    for (i, &token) in parts.iter().enumerate().rev() {
        match (i, token) {
            // Remote portion is socks?
            (i, "socks" | "udpsocks") if i == last => {
                r.socks = true;
                r.udpsocks = token == "udpsocks";
                continue;
            }
            // Local portion is stdio?
            (0, "stdio") => {
                r.stdio = true;
                continue;
            }
            _ => {}
        }
        let (p, proto) = l4_proto(token);
        let p = p.as_str();
        if !proto.is_empty() {
            if r.remote_port.is_empty() {
                r.remote_proto = proto;
            } else if r.local_proto.is_empty() {
                r.local_proto = proto;
            }
        }
        if is_port(p) {
            if r.udpsocks && !r.local_port.is_empty() {
                return Err(RemoteError::UdpSocksSharedPort);
            }
            if !r.socks && r.remote_port.is_empty() {
                r.remote_port = p.to_string();
            }
            r.local_port = p.to_string();
            continue;
        }
        if r.udpsocks {
            if p.parse::<i64>().is_ok() {
                return Err(RemoteError::UdpSocksPortRange);
            }
            if !r.local_host.is_empty() {
                return Err(RemoteError::UdpSocksOneInterface);
            }
        }
        if !r.socks && r.remote_port.is_empty() && r.local_port.is_empty() {
            return Err(RemoteError::MissingPorts);
        }
        if !is_host(p) {
            return Err(RemoteError::InvalidHost);
        }
        if !r.socks && r.remote_host.is_empty() {
            r.remote_host = p.to_string();
        } else {
            r.local_host = p.to_string();
        }
    }
    r.apply_defaults();
    r.validate()?;
    Ok(r)
}

impl Remote {
    /// Fills in the fields the remote string left out (the "remote string parsed, apply
    /// defaults" step of Go's `DecodeRemote`).
    fn apply_defaults(&mut self) {
        if self.socks {
            if self.local_host.is_empty() {
                self.local_host = "127.0.0.1".into();
            }
            if self.local_port.is_empty() {
                self.local_port = "1080".into();
            }
        } else {
            if self.local_host.is_empty() {
                self.local_host = "0.0.0.0".into();
            }
            if self.remote_host.is_empty() {
                self.remote_host = "127.0.0.1".into();
            }
        }
        if self.remote_proto.is_empty() {
            self.remote_proto = "tcp".into();
        }
        if self.local_proto.is_empty() {
            self.local_proto = self.remote_proto.clone();
        }
    }

    /// Rejects combinations that are well-formed individually but unsupported together
    /// (the post-defaults checks of Go's `DecodeRemote`).
    fn validate(&self) -> Result<(), RemoteError> {
        if self.local_proto != self.remote_proto {
            // Go: "TODO support cross protocol".
            return Err(RemoteError::CrossProtocol);
        }
        if self.socks && self.remote_proto != "tcp" {
            return Err(RemoteError::SocksRequiresTcp);
        }
        if self.udpsocks && self.stdio {
            return Err(RemoteError::UdpSocksStdio);
        }
        if self.stdio && self.reverse {
            return Err(RemoteError::StdioReversed);
        }
        Ok(())
    }

    /// `/udp` for UDP remotes, nothing for TCP.
    fn udp_suffix(&self) -> &'static str {
        if self.remote_proto == "udp" {
            "/udp"
        } else {
            ""
        }
    }

    /// The decodable form (Go `Encode`).
    pub fn encode(&self) -> String {
        let mut r = self.clone();
        if r.local_port.is_empty() {
            r.local_port = r.remote_port.clone();
        }
        let prefix = if r.reverse { REVERSE_PREFIX } else { "" };
        format!("{prefix}{}:{}{}", r.local(), r.remote(), r.udp_suffix())
    }

    /// The decodable local portion (Go `Local`).
    pub fn local(&self) -> String {
        if self.stdio {
            return "stdio".into();
        }
        format!("{}:{}", self.local_host, self.local_port)
    }

    /// The decodable remote portion (Go `Remote`).
    pub fn remote(&self) -> String {
        if self.udpsocks {
            return "udpsocks".into();
        }
        if self.socks {
            return "socks".into();
        }
        format!("{}:{}", self.remote_host, self.remote_port)
    }

    /// The string matched against authfile regexes (Go `UserAddr`).
    pub fn user_addr(&self) -> String {
        if self.reverse {
            return format!("{REVERSE_PREFIX}{}:{}", self.local_host, self.local_port);
        }
        if self.socks {
            return "socks".into();
        }
        format!("{}:{}", self.remote_host, self.remote_port)
    }
}

/// The log form `local=>remote` (Go `String`).
impl std::fmt::Display for Remote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.reverse {
            f.write_str(REVERSE_PREFIX)?;
        }
        // Go's TrimPrefix removes the prefix at most once.
        let local = self.local();
        let remote = self.remote();
        let local = local.strip_prefix("0.0.0.0:").unwrap_or(&local);
        let remote = remote.strip_prefix("127.0.0.1:").unwrap_or(&remote);
        write!(f, "{local}=>{remote}")?;
        f.write_str(self.udp_suffix())
    }
}
