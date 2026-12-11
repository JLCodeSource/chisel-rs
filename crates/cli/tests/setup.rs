//! `chisel setup` (crs-daw6): every question is also a flag, defaults grant nothing, and the
//! config file it writes is one `chisel server` and `chisel client` run from.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("chisel-setup-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn chisel(args: &[&str], home: &Path, input: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_chisel"))
        .args(args)
        .env("HOME", home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("CHISEL_CONFIG")
        .env_remove("APPDATA")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The command may exit before it reads: a broken pipe is not the failure to report.
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    child.wait_with_output().unwrap()
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn config(home: &Path) -> serde_json::Value {
    let path = home.join(".config/chisel/config.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn a_server_is_set_up_by_flags_and_offers_nothing_unasked() {
    let home = dir("server");
    let url = "https://chisel.example.com";
    let out = chisel(
        &["setup", "--role", "server", "--url", url, "--yes"],
        &home,
        "",
    );
    assert!(out.status.success(), "{}", text(&out));
    assert!(text(&out).contains("tls_cert"), "{}", text(&out));
    let file = config(&home);
    assert_eq!(file["public_url"], url);
    let server = &file["server"];
    assert_eq!(server["extended"], true);
    assert_eq!(server["extension_domain"], "chisel.example.com");
    assert!(server.get("vpn_offer").is_none(), "{server}");
    for key in ["keyfile", "identities", "invites"] {
        let path = server[key].as_str().unwrap();
        assert!(
            key == "invites" || std::path::Path::new(path).exists(),
            "{path}"
        );
    }
    // The file is enough for an invite.
    let out = chisel(&["invite", "gw"], &home, "");
    // The output holds the token, so it is not printed.
    assert!(out.status.success(), "invite failed: {}", out.status);
    assert!(text(&out).contains("chisel join chisel-join-1:"), "no join line");
}

#[test]
fn the_questions_are_asked_and_answered_on_standard_input() {
    let home = dir("asked");
    // Role, URL, port (default), offers between boxes.
    let out = chisel(&["setup"], &home, "server\nhttp://10.1.2.3:9000\n\ny\n");
    assert!(out.status.success(), "{}", text(&out));
    let server = &config(&home)["server"];
    assert_eq!(server["port"], "9000");
    assert_eq!(server["vpn"], true);
    assert_eq!(server["vpn_offer"], true);
}

#[test]
fn a_node_without_a_token_gets_a_key_and_is_told_how_to_be_let_in() {
    let home = dir("node");
    let out = chisel(
        &[
            "setup",
            "--role",
            "node",
            "--server",
            "https://chisel.example.com",
            "--fingerprint",
            "abc=",
            "--remote",
            "3000",
            "--yes",
        ],
        &home,
        "",
    );
    assert!(out.status.success(), "{}", text(&out));
    let client = &config(&home)["client"];
    assert_eq!(client["server"], "https://chisel.example.com");
    assert_eq!(client["remotes"], serde_json::json!(["3000"]));
    assert!(client.get("vpn_offer").is_none(), "{client}");
    assert!(std::path::Path::new(client["identity"].as_str().unwrap()).exists());
    assert!(text(&out).contains("ssh-ed25519 "), "{}", text(&out));
}

#[test]
fn setup_without_a_role_or_a_url_says_what_is_missing() {
    let home = dir("missing");
    for args in [
        &["setup", "--yes"][..],
        &["setup", "--role", "server", "--yes"],
    ] {
        let out = chisel(args, &home, "");
        assert!(!out.status.success(), "{}", text(&out));
        assert!(text(&out).contains("--"), "{}", text(&out));
    }
    assert!(!home.join(".config/chisel/config.json").exists());
}

#[test]
fn help_setup_walks_through_both_boxes() {
    let home = dir("help");
    let out = chisel(&["help", "setup"], &home, "");
    assert!(out.status.success(), "{}", text(&out));
    for phrase in ["chisel setup", "chisel invite", "chisel join", "--offer"] {
        assert!(text(&out).contains(phrase), "{phrase}: {}", text(&out));
    }
}

/// Kills the server however the test ends.
struct Running(std::process::Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Live reload (decision 0015 §17): a running server takes a changed config file, and keeps
/// its settings through a file that does not load.
#[test]
fn a_running_server_follows_its_config_file() {
    use std::io::{BufRead, BufReader};
    let home = dir("reload");
    let path = home.join("c.json");
    let write = |text: &str| std::fs::write(&path, text).unwrap();
    write(r#"{"server": {"host": "127.0.0.1", "port": "0"}}"#);
    let child = Command::new(env!("CARGO_BIN_EXE_chisel"))
        .args(["server", "--config", path.to_str().unwrap()])
        .env_remove("HOST")
        .env_remove("PORT")
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut child = Running(child);
    let mut lines = BufReader::new(child.0.stderr.take().unwrap()).lines();
    let (found, seen) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        while let Some(Ok(line)) = lines.next() {
            let _ = found.send(line);
        }
    });
    let wait_for = |what: &str| {
        let deadline = std::time::Duration::from_secs(20);
        loop {
            match seen.recv_timeout(deadline) {
                Ok(line) if line.contains(what) => return,
                Ok(_) => {}
                Err(_) => panic!("no {what:?} line"),
            }
        }
    };
    wait_for("Listening");
    write("{");
    wait_for("keeping the running settings");
    write(r#"{"server": {"host": "127.0.0.1", "port": "0", "socks5": true}}"#);
    wait_for("restarting");
    wait_for("Listening");
}
