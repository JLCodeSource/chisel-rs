//! `chisel setup`: the questions a new box needs answering (decision 0015 §17). Every question
//! is also a flag, and nothing is offered or granted unless the answer says so.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use clap::Args;
use serde_json::{Value, json};

use super::{config_file, join};

/// Set this box up: ask the questions and write the config file.
#[derive(Args, Debug, Clone, Default)]
#[command(override_usage = "chisel setup [options]")]
pub struct SetupArgs {
    /// `server` (reachable by the others) or `node` (dials in).
    #[arg(long)]
    pub role: Option<String>,
    /// Server: its public URL, as the others reach it.
    #[arg(long)]
    pub url: Option<String>,
    /// Server: the port to listen on (default: the URL's, else 8080).
    #[arg(long)]
    pub port: Option<String>,
    /// Server: let the boxes offer networks to each other.
    #[arg(long)]
    pub offers: bool,
    /// Node: the token of a `chisel invite`, which does the rest.
    #[arg(long, env = "CHISEL_JOIN_TOKEN", hide_env_values = true)]
    pub token: Option<join::Secret>,
    /// Node without a token: the server's URL.
    #[arg(long)]
    pub server: Option<String>,
    /// Node without a token: the server's fingerprint.
    #[arg(long)]
    pub fingerprint: Option<String>,
    /// Node: a network to offer to the others (repeatable).
    #[arg(long, value_name = "NET")]
    pub offer: Vec<String>,
    /// Node: what to reach, as a remote such as 3000 or 8080:host:80 (repeatable).
    #[arg(long, value_name = "REMOTE")]
    pub remote: Vec<String>,
    /// The config file to write (default: ~/.config/chisel/config.json).
    #[arg(long)]
    pub config: Option<String>,
    /// Ask nothing: what is not given by a flag takes its default.
    #[arg(long, short)]
    pub yes: bool,
    /// Replace settings the config file already has.
    #[arg(long)]
    pub force: bool,
    /// Install a systemd user unit that runs this box (Linux).
    #[arg(long)]
    pub service: bool,
}

/// Asks on standard error and reads standard input; at its end every answer is empty.
struct Questions {
    silent: bool,
}

impl Questions {
    /// The flag's value, else the answer, else `None`.
    fn ask(&self, given: Option<&String>, question: &str) -> Result<Option<String>, String> {
        if let Some(value) = given {
            return Ok(Some(value.clone()));
        }
        if self.silent {
            return Ok(None);
        }
        eprint!("{question} ");
        std::io::stderr().flush().map_err(|e| e.to_string())?;
        let mut line = String::new();
        std::io::stdin()
            .lock()
            .read_line(&mut line)
            .map_err(|e| e.to_string())?;
        let answer = line.trim();
        Ok((!answer.is_empty()).then(|| answer.to_owned()))
    }

    /// The flag's values, else the words of the answer.
    fn list(&self, given: &[String], question: &str) -> Result<Vec<String>, String> {
        if !given.is_empty() {
            return Ok(given.to_vec());
        }
        let answer = self.ask(None, question)?.unwrap_or_default();
        Ok(answer
            .split([' ', ','])
            .filter(|w| !w.is_empty())
            .map(str::to_owned)
            .collect())
    }

    fn yes(&self, given: bool, question: &str) -> Result<bool, String> {
        if given {
            return Ok(true);
        }
        let answer = self.ask(None, question)?.unwrap_or_default();
        Ok(matches!(answer.to_ascii_lowercase().as_str(), "y" | "yes"))
    }
}

/// The networks this machine is directly on, from Linux's `/proc/net/route` text: what the
/// wizard suggests offering. Container and loopback interfaces are left out.
fn connected_networks(route: &str) -> Vec<String> {
    let mut found: Vec<String> = route
        .lines()
        .skip(1)
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let (interface, destination, gateway, mask) = (
                fields.first()?,
                fields.get(1)?,
                fields.get(2)?,
                fields.get(7)?,
            );
            let virtual_interface = ["lo", "docker", "br-", "veth", "virbr"]
                .iter()
                .any(|p| interface.starts_with(p));
            // The kernel prints the address bytes in memory order.
            let address = |hex: &str| u32::from_str_radix(hex, 16).ok().map(u32::to_le_bytes);
            let to = std::net::Ipv4Addr::from(address(destination)?);
            let bits = u32::from_ne_bytes(address(mask)?).count_ones();
            let local = *gateway == "00000000" && bits > 0 && !to.is_link_local();
            (local && !virtual_interface).then(|| format!("{to}/{bits}"))
        })
        .collect();
    found.sort();
    found.dedup();
    found
}

pub fn run(args: SetupArgs) -> Result<(), String> {
    let ask = Questions { silent: args.yes };
    let config = config_file::target(args.config.as_deref())?;
    let config = std::path::absolute(config).map_err(|e| e.to_string())?;
    let role = ask.ask(
        args.role.as_ref(),
        "Is this box the server the others can reach, or a node that dials in? [server/node]",
    )?;
    match role.as_deref() {
        Some("server") => server(&args, &ask, &config),
        Some("node") => node(&args, &ask, &config),
        _ => Err("say what this box is: --role server or --role node".into()),
    }
}

/// The host and port of an `http(s)://` URL; the port empty when it names none.
fn host_and_port(url: &str) -> Result<(String, String), String> {
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))
        .ok_or_else(|| format!("--url {url:?}: expected http://host or https://host"))?;
    let authority = rest.split('/').next().unwrap_or_default();
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) if !port.contains(']') => (host, port),
        _ => (authority, ""),
    };
    if host.is_empty() {
        return Err(format!("--url {url:?} names no host"));
    }
    Ok((host.to_owned(), port.to_owned()))
}

/// The extension domain of a server at `host`: its name, or a stand-in for an address.
fn domain_of(host: &str) -> String {
    let name = host.to_ascii_lowercase();
    let address = name.starts_with('[') || name.parse::<std::net::IpAddr>().is_ok();
    match !address && chisel_core::extensions::validate_domain(&name).is_ok() {
        true => name,
        false => "chisel.internal".into(),
    }
}

fn server(args: &SetupArgs, ask: &Questions, config: &Path) -> Result<(), String> {
    let url = ask
        .ask(
            args.url.as_ref(),
            "The URL the others reach it at (https://host or http://host:port):",
        )?
        .ok_or("--url is needed: the address the other boxes reach this one at")?;
    let (host, url_port) = host_and_port(&url)?;
    let default_port = match url_port.as_str() {
        "" => "8080",
        port => port,
    };
    let port = ask
        .ask(
            args.port.as_ref(),
            &format!("Port to listen on [{default_port}]:"),
        )?
        .unwrap_or_else(|| default_port.to_owned());
    let offers = ask.yes(
        args.offers,
        "May boxes offer their networks to each other? [y/N]",
    )?;
    free(config, "server", args.force)?;
    let file = |name: &str| config.with_file_name(name).display().to_string();
    let (key, identities) = (file("server.key"), file("identities.json"));
    if !Path::new(&key).exists() {
        let mut pem = Vec::new();
        chisel_core::keys::generate_key_file("-", "", &mut pem)?;
        let pem = String::from_utf8(pem).map_err(|e| e.to_string())?;
        config_file::write_private_file(Path::new(&key), &pem)?;
    }
    if !Path::new(&identities).exists() {
        config_file::write_private_file(Path::new(&identities), "{}\n")?;
    }
    let mut section = json!({
        "port": port,
        "extended": true,
        "extension_domain": domain_of(&host),
        "keyfile": key,
        "identities": identities,
        "invites": file("invites.json"),
    });
    if offers {
        section["vpn"] = json!(true);
        section["vpn_offer"] = json!(true);
    }
    config_file::save_value(config, "server", section)?;
    config_file::save_value(config, "public_url", json!(url))?;
    println!("Settings written to {}", config.display());
    if url.starts_with("https://") {
        println!(
            "No TLS certificate is set up: add \"tls_key\" and \"tls_cert\" (or \"tls_domain\") \
             to the server settings, or end TLS in a proxy in front."
        );
    }
    println!("Start it with: chisel server");
    println!("Let a box in with: chisel invite <name>");
    service(args.service, "server", config)
}

fn node(args: &SetupArgs, ask: &Questions, config: &Path) -> Result<(), String> {
    let token = ask.ask(
        args.token.as_ref().map(|secret| &secret.0),
        "The token from `chisel invite` on the server (blank if you have none):",
    )?;
    let found = std::fs::read_to_string("/proc/net/route")
        .map(|text| connected_networks(&text))
        .unwrap_or_default();
    let suggestion = match found.is_empty() {
        true => String::new(),
        false => format!(" Found here: {}.", found.join(", ")),
    };
    let offer = ask.list(
        &args.offer,
        &format!("Networks to offer to the others (blank for none).{suggestion}"),
    )?;
    let remotes = ask.list(
        &args.remote,
        "What to reach, as remotes such as 3000 or 8080:host:80 (blank for none):",
    )?;
    if let Some(token) = token {
        join::run(join::JoinArgs {
            token: Some(token.into()),
            offer,
            config: Some(config.display().to_string()),
            force: args.force,
            ..join::JoinArgs::default()
        })?;
        if !remotes.is_empty() {
            config_file::set_in_section(config, "client", "remotes", json!(remotes))?;
        }
        return service(args.service, "client", config);
    }
    let url = ask
        .ask(args.server.as_ref(), "The server's URL:")?
        .ok_or("--server (or --token) is needed: where this box connects to")?;
    let fingerprint = ask.ask(
        args.fingerprint.as_ref(),
        "The server's fingerprint (it prints it at startup; blank to skip):",
    )?;
    config_file::free_for_client(config, &url, args.force)?;
    let identity: PathBuf = config.with_file_name("id_ed25519");
    let public = join::public_key(&identity)?;
    let mut section = json!({
        "server": url,
        "extended": true,
        "identity": identity.display().to_string(),
    });
    if let Some(fingerprint) = fingerprint {
        section["fingerprint"] = Value::String(fingerprint);
    }
    if !remotes.is_empty() {
        section["remotes"] = json!(remotes);
    }
    if !offer.is_empty() {
        section["vpn_offer"] = json!(offer);
        section["extension_domain"] = json!(domain_of(&host_and_port(&url)?.0));
    }
    config_file::save_value(config, "client", section)?;
    println!("Settings written to {}", config.display());
    println!("The server does not know this box yet. Either ask for `chisel invite <name>` there");
    println!("and run `chisel join <token>` here, or add this public key to its identities file:");
    println!("{public}");
    service(args.service, "client", config)
}

/// Refuses to replace a section that is already there, unless `force`.
fn free(config: &Path, name: &str, force: bool) -> Result<(), String> {
    if !force && config_file::has_section(config, name)? {
        return Err(format!(
            "{} already has a \"{name}\" section: use another --config, or --force to replace it",
            config.display()
        ));
    }
    Ok(())
}

/// Prints how to run `role` as a service, and with `--service` writes the systemd user unit.
fn service(install: bool, role: &str, config: &Path) -> Result<(), String> {
    if !install {
        return Ok(());
    }
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    let name = format!("chisel-{role}.service");
    let unit = format!(
        "[Unit]\nDescription=chisel {role}\nAfter=network-online.target\n\n\
         [Service]\nExecStart=\"{}\" {role} --config \"{}\"\nRestart=on-failure\n\n\
         [Install]\nWantedBy=default.target\n",
        program.display(),
        config.display()
    );
    // `config.json` is in `<config home>/chisel`; units are in `<config home>/systemd/user`.
    let home = config_file::default_path(&|k| std::env::var(k).ok())
        .and_then(|p| Some(p.parent()?.parent()?.to_owned()))
        .ok_or("no home directory for the systemd unit")?;
    let path = home.join("systemd").join("user").join(&name);
    config_file::write_private_file(&path, &unit)?;
    println!("Wrote {}", path.display());
    println!("Start it now and at login with: systemctl --user enable --now {name}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_suggested_networks_are_the_connected_ones() {
        let route = "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\n\
            eth0\t00000000\t0101A8C0\t0003\t0\t0\t100\t00000000\n\
            eth0\t0001A8C0\t00000000\t0001\t0\t0\t100\t00FFFFFF\n\
            wlan0\t0000FEA9\t00000000\t0001\t0\t0\t1000\t0000FFFF\n\
            docker0\t000011AC\t00000000\t0001\t0\t0\t0\t0000FFFF\n";
        assert_eq!(connected_networks(route), ["192.168.1.0/24"]);
        assert!(connected_networks("").is_empty());
    }

    #[test]
    fn the_domain_comes_from_the_urls_host() {
        let host = |url| host_and_port(url).unwrap();
        assert_eq!(host("https://Chisel.example.com/x").1, "");
        assert_eq!(
            domain_of(&host("https://Chisel.example.com").0),
            "chisel.example.com"
        );
        assert_eq!(host("http://10.0.0.1:9000").1, "9000");
        assert_eq!(domain_of("10.0.0.1"), "chisel.internal");
        assert_eq!(domain_of(&host("http://[::1]:80").0), "chisel.internal");
        assert!(host_and_port("chisel.example.com").is_err());
    }
}
