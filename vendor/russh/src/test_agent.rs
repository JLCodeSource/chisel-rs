//! Test support for the ssh-agent tests (crs-kb92, test-only, not a `CHISEL PATCH`).

use std::path::Path;

use tokio::net::UnixStream;

/// Connect to the ssh-agent listening on `path`, once its socket exists.
pub(crate) async fn connect_agent(path: &Path) -> std::io::Result<UnixStream> {
    while path.canonicalize().is_err() {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    UnixStream::connect(path).await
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
