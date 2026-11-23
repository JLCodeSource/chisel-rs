//! Throwaway spike (crs-7lg.3): can a russh server accept the stock Go chisel client?
use tokio::net::TcpListener;

/// Serve chisel (WS upgrade with `chisel-v3` -> SSH server) on `listener` forever.
pub async fn serve(_listener: TcpListener) -> anyhow::Result<()> {
    std::future::pending().await
}
