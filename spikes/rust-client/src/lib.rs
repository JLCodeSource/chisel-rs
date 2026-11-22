//! Throwaway spike: russh + tokio-tungstenite client for stock Go chisel.

/// Connect to `ws_url`, authenticate, send the chisel config with `remote`,
/// open a "chisel" channel to `remote`, write `payload` and return the echo.
pub async fn connect_and_echo(
    _ws_url: &str,
    _user: &str,
    _pass: &str,
    _remote: &str,
    _payload: &[u8],
) -> anyhow::Result<Vec<u8>> {
    anyhow::bail!("not implemented")
}
