//! The service: its configuration, its storage and its router.

use std::fmt;
use std::path::PathBuf;

use axum::Router;

use crate::clock::Clock;

/// How a service runs.
#[derive(Clone, Debug)]
pub struct Config {
    /// The origin browsers and CLIs use, `https://host[:port]`: the `Origin` and `Host` checks
    /// compare against it.
    pub origin: String,
    /// The domain of the sign-in namespace `chisel-control-login@<domain>`.
    pub domain: String,
    /// The SQLite file; `None` for an in-memory database (tests).
    pub database: Option<PathBuf>,
    /// The frontend build; `None` for the placeholder page.
    pub frontend: Option<PathBuf>,
    pub clock: Clock,
}

/// Why the service could not start.
#[derive(Debug)]
pub enum Error {
    /// The configuration is wrong.
    Config(String),
    /// The database failed.
    Storage(crate::data::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Config(why) => write!(f, "config: {why}"),
            Error::Storage(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for Error {}

/// A control plane.
#[derive(Clone)]
pub struct Service {}

impl Service {
    /// Opens the database and makes the service.
    pub fn open(config: Config) -> Result<Service, Error> {
        let _ = config;
        todo!()
    }

    /// Whether no tenant exists yet, so set-up is needed.
    pub fn needs_setup(&self) -> Result<bool, Error> {
        todo!()
    }

    /// A fresh one-time set-up token (256 bits), replacing any earlier one: whoever presents
    /// it names a new tenant and registers its first owner (0023 §3, bootstrap).
    pub fn issue_setup_token(&self) -> String {
        todo!()
    }

    /// The HTTP routes: the control API under `/api/v1`, and the frontend.
    pub fn router(&self) -> Router {
        todo!()
    }
}
