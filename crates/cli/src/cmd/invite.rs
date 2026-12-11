//! `chisel invite`: the server operator's half of a join (decision 0015 §16).

use std::time::{SystemTime, UNIX_EPOCH};

use chisel_core::duration::parse_duration;
use chisel_core::join::{DEFAULT_TTL, Grants, Invites, Reach, Token};
use chisel_rs::server::{Config, Server};
use clap::Args;

use super::config_file;

/// Invite a new box: print the one `chisel join` line it needs.
#[derive(Args, Debug, Clone, Default)]
#[command(override_usage = "chisel invite <name> [options]")]
pub struct InviteArgs {
    /// The identity the new box will be.
    pub name: String,
    /// A network the box may offer to the others (repeatable).
    #[arg(long, value_name = "NET")]
    pub offer: Vec<String>,
    /// A network another identity offers that the box may reach (repeatable).
    #[arg(long, value_name = "NAME:NET")]
    pub reach: Vec<String>,
    /// A network the box may reach through the server's own egress (repeatable).
    #[arg(long, value_name = "NET")]
    pub allow: Vec<String>,
    /// A remote the box may ask for, as in an authfile (repeatable).
    #[arg(long, value_name = "REGEX")]
    pub remote: Vec<String>,
    /// How long the token works, up to 24h.
    #[arg(long)]
    pub ttl: Option<String>,
    /// The server's public URL, as the new box reaches it.
    #[arg(long)]
    pub url: Option<String>,
    /// The server's host key file, for the fingerprint the new box pins.
    #[arg(long)]
    pub keyfile: Option<String>,
    /// The server's pending invites file (its `--invites`).
    #[arg(long)]
    pub invites: Option<String>,
    /// The server's `--extension-domain`.
    #[arg(long)]
    pub extension_domain: Option<String>,
    /// Take what is not given from this config file's server settings.
    #[arg(long)]
    pub config: Option<String>,
    /// Withdraw the name's pending invite instead.
    #[arg(long)]
    pub revoke: bool,
}

pub fn run(args: InviteArgs) -> Result<(), String> {
    let file = config_file::load(args.config.as_deref())?;
    let setting = |flag: &Option<String>, key: &str, name: &str| {
        flag.clone()
            .or_else(|| file.server_setting(key))
            .ok_or_else(|| {
                format!("--{name} is needed (or \"{key}\" in the config file: see `chisel setup`)")
            })
    };
    let invites = Invites::new(setting(&args.invites, "invites", "invites")?);
    if args.revoke {
        return match invites.revoke(&args.name)? {
            true => {
                eprintln!("Withdrawn: the invite for {:?}", args.name);
                Ok(())
            }
            false => Err(format!("no pending invite for {:?}", args.name)),
        };
    }
    let url = args
        .url
        .clone()
        .or_else(|| file.public_url())
        .ok_or("--url is needed: the server's address as the new box reaches it")?;
    let domain = setting(
        &args.extension_domain,
        "extension_domain",
        "extension-domain",
    )?;
    let mut config = Config::default();
    config.key_file = setting(&args.keyfile, "keyfile", "keyfile")?;
    let fingerprint = Server::new(config)
        .map_err(|e| e.to_string())?
        .fingerprint()
        .to_owned();
    let ttl = match &args.ttl {
        Some(text) => parse_duration(text).map_err(|e| format!("--ttl: {e}"))?,
        None => DEFAULT_TTL,
    };
    let reach = args
        .reach
        .iter()
        .map(|text| {
            let (from, to) = text
                .split_once(':')
                .ok_or_else(|| format!("--reach {text:?}: expected NAME:NET"))?;
            Ok(Reach {
                from: from.to_owned(),
                to: to.to_owned(),
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let grants = Grants {
        remotes: args.remote.clone(),
        offer: args.offer.clone(),
        reach,
        allow: args.allow.clone(),
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let secret = invites.add(&args.name, &grants, ttl, now)?;
    let token = Token {
        url,
        fingerprint,
        domain,
        secret,
    };
    eprintln!(
        "Run this on the new box within {} minutes. It works once.",
        ttl.as_secs() / 60
    );
    println!("chisel join {}", token.encode());
    Ok(())
}
