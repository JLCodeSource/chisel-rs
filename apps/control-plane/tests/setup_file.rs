//! The one-time set-up URL is handed over in a file only its owner can read, never on stdout,
//! which often ends up in the journal or a container's log (0023 §3, bootstrap).
#![cfg(unix)]

use std::io::{BufRead, BufReader};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

/// A fresh directory for one test's database.
fn data_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "chisel-control-plane-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn start(database: &Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_chisel-control-plane"))
        .args([
            "--origin",
            "https://control.test",
            "--domain",
            "chisel.test",
        ])
        .arg("--database")
        .arg(database)
        .args(["--listen", "127.0.0.1:0"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

/// What the service printed up to the line saying it serves (or until it exited), and its
/// stderr if it exited.
fn output(mut child: Child) -> (String, String) {
    let mut seen = String::new();
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        let line = line.unwrap();
        seen.push_str(&line);
        seen.push('\n');
        if line.contains("serving") {
            break;
        }
    }
    let _ = child.kill();
    let out = child.wait_with_output().unwrap();
    (seen, String::from_utf8_lossy(&out.stderr).into_owned())
}

#[test]
fn the_set_up_url_goes_to_an_owner_only_file_never_stdout() {
    let dir = data_dir("setup-file");
    let database = dir.join("control.sqlite");
    let (stdout, stderr) = output(start(&database));
    assert!(!stdout.contains("token="), "the set-up token is on stdout");
    let file = dir.join("control.sqlite.setup-url");
    assert!(
        stdout.contains(&file.display().to_string()),
        "stdout names the file: {stdout}{stderr}"
    );
    let mode = std::fs::metadata(&file).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600, "only its owner reads it");
    let url = std::fs::read_to_string(&file).unwrap();
    let token = url
        .trim()
        .strip_prefix("https://control.test/setup#token=")
        .unwrap_or_else(|| panic!("the file holds the set-up URL"));
    assert_eq!(token.len(), 64);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_set_up_file_never_follows_a_link() {
    let dir = data_dir("setup-link");
    let database = dir.join("control.sqlite");
    let target = dir.join("elsewhere");
    std::fs::write(&target, "untouched").unwrap();
    symlink(&target, dir.join("control.sqlite.setup-url")).unwrap();
    output(start(&database));
    assert_eq!(
        std::fs::read_to_string(&target).unwrap(),
        "untouched",
        "the URL was written through a link"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
