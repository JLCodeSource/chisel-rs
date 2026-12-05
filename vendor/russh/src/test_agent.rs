//! Test support for the ssh-agent tests (crs-kb92, test-only, not a `CHISEL PATCH`).

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use tempfile::TempDir;
use tokio::net::UnixStream;
use tokio::process::Child;

/// Spawn `ssh-agent -D` on a socket in a fresh temporary directory and wait until it accepts.
/// Keep the returned `TempDir` alive as long as the agent is in use.
pub(crate) async fn spawn_agent() -> std::io::Result<(Child, PathBuf, TempDir)> {
    let dir = tempfile::tempdir()?;
    let agent_path = dir.path().join("agent");
    let agent = tokio::process::Command::new("ssh-agent")
        .arg("-a")
        .arg(&agent_path)
        .arg("-D")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    connect_agent(&agent_path).await?;
    Ok((agent, agent_path, dir))
}

/// How long a test waits for a freshly spawned ssh-agent to accept.
const AGENT_READY: Duration = Duration::from_secs(10);

/// Connect to the ssh-agent at `path`, retrying until it accepts. ssh-agent creates the socket
/// file at `bind` and accepts only after `listen`, so until then a connect fails with
/// `NotFound` (no file yet) or `ConnectionRefused` (file, no listener).
pub(crate) async fn connect_agent(path: &Path) -> std::io::Result<UnixStream> {
    let deadline = Instant::now() + AGENT_READY;
    loop {
        match UnixStream::connect(path).await {
            Err(e)
                if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused)
                    && Instant::now() < deadline =>
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            result => return result,
        }
    }
}

#[cfg(test)]
mod test {
    use std::time::Duration;

    use tokio::net::UnixListener;

    use super::connect_agent;

    /// ssh-agent creates its socket file at `bind` and accepts only after `listen`, so the
    /// file can exist while a connect is refused. A regular file at the path stands in for that
    /// window; the real listener replaces it 200ms later, as a slow runner might.
    #[tokio::test]
    async fn connect_agent_waits_until_the_socket_accepts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agent");
        std::fs::write(&path, b"").unwrap();
        let listen_at = path.clone();
        let listener = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            std::fs::remove_file(&listen_at).unwrap();
            let listener = UnixListener::bind(&listen_at).unwrap();
            listener.accept().await.unwrap();
        });
        connect_agent(&path)
            .await
            .expect("connect_agent gave up before the socket accepted");
        listener.await.unwrap();
    }
}
