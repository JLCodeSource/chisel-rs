//! Go sets `TCP_NODELAY` on every TCP connection (net/tcpsock_posix.go `newTCPConn`);
//! without it Nagle + delayed ACK stalls each small transfer ~40 ms (bead pf-ifk).

use std::fs;
use std::path::Path;

use chisel_tunnel::tcp;
use tokio::net::TcpListener;

#[tokio::test]
async fn dialed_and_accepted_sockets_have_nodelay() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (dialed, accepted) = tokio::join!(tcp::connect(addr), tcp::accept(&listener));
    assert!(dialed.unwrap().nodelay().unwrap(), "dialed socket");
    assert!(accepted.unwrap().nodelay().unwrap(), "accepted socket");
}

fn rust_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// Production code must not open raw tokio TCP sockets: they would skip `TCP_NODELAY`.
#[test]
fn production_code_uses_the_tcp_helpers() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut offenders = Vec::new();
    for krate in ["client", "server", "tunnel"] {
        let mut files = Vec::new();
        rust_files(&crates.join(krate).join("src"), &mut files);
        for file in files {
            // tcp.rs holds the helpers; a `tests.rs` is a test module of its own
            // (`#[cfg(test)] mod tests;`), compiled only for tests.
            if file
                .file_name()
                .is_some_and(|n| n == "tcp.rs" || n == "tests.rs")
            {
                continue;
            }
            let src = fs::read_to_string(&file).unwrap();
            let production = src.split("#[cfg(test)]").next().unwrap();
            for (n, line) in production.lines().enumerate() {
                if line.contains("TcpStream::connect(") || line.contains("listener.accept()") {
                    offenders.push(format!(
                        "{}:{}: {}",
                        file.strip_prefix(crates).unwrap().display(),
                        n + 1,
                        line.trim()
                    ));
                }
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "raw sockets:\n{}",
        offenders.join("\n")
    );
}
