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

/// A parsed remote, with defaults applied (port of Go's `settings.Remote`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Remote {
    pub local_host: String,
    pub local_port: String,
    pub local_proto: String,
    pub remote_host: String,
    pub remote_port: String,
    pub remote_proto: String,
    pub socks: bool,
    pub udpsocks: bool,
    pub reverse: bool,
    pub stdio: bool,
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

/// Parses a remote string such as `R:3000:google.com:80` (port of Go's `DecodeRemote`).
pub fn decode_remote(s: &str) -> Result<Remote, RemoteError> {
    let _ = s;
    Err(RemoteError::Invalid)
}

impl Remote {
    /// The decodable form (Go `Encode`).
    pub fn encode(&self) -> String {
        String::new()
    }

    /// The decodable local portion (Go `Local`).
    pub fn local(&self) -> String {
        String::new()
    }

    /// The decodable remote portion (Go `Remote`).
    pub fn remote(&self) -> String {
        String::new()
    }

    /// The string matched against authfile regexes (Go `UserAddr`).
    pub fn user_addr(&self) -> String {
        String::new()
    }
}

/// The log form `local=>remote` (Go `String`).
impl std::fmt::Display for Remote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("")
    }
}
