//! What the current connection agreed for its key exchange (crs-nuc5).

/// The key exchanges of the current connection, for [`Client::negotiated`](crate::Client::negotiated).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Negotiated {
    /// The SSH key exchange, by its wire name, for example `mlkem768x25519-sha256` (hybrid
    /// post-quantum) or `curve25519-sha256` (classical).
    pub ssh_kex: String,
    /// The TLS key-exchange group of the connection to the server, for example
    /// `X25519MLKEM768` (hybrid post-quantum) or `X25519` (classical). `None` without TLS, and
    /// for a hop reached through a previous hop's session.
    pub tls_group: Option<String>,
}

impl Negotiated {
    /// Whether every key exchange of the connection is a hybrid post-quantum one: the SSH
    /// exchange is, and so is the TLS group where there is one.
    pub fn post_quantum(&self) -> bool {
        self.ssh_kex.starts_with("mlkem")
            && self
                .tls_group
                .as_deref()
                .is_none_or(|g| g.contains("MLKEM"))
    }
}
