//! Go's `keepAliveLoop` (`share/tunnel/tunnel.go:189-232`): ping every interval, give up on the
//! first failed or late reply. Shared by the client and the server.

use std::future::Future;
use std::time::Duration;

/// Ping every `interval`; each ping must be answered within `timeout`. Returns why the
/// connection should be closed: the ping's own error, or `ping timeout`.
pub async fn run<F, Fut>(interval: Duration, timeout: Duration, mut ping: F) -> String
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<(), String>>,
{
    let mut ticker = tokio::time::interval_at(tokio::time::Instant::now() + interval, interval);
    loop {
        ticker.tick().await;
        match tokio::time::timeout(timeout, ping()).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => return e,
            Err(_) => return "ping timeout".into(),
        }
    }
}

/// A ping reply is fine when it carries no payload or `pong`, whether the peer answered success
/// or failure (Go only checks the payload, `tunnel.go:222-226`).
pub fn check_pong(reply: Result<Vec<u8>, impl std::fmt::Display>) -> Result<(), String> {
    match reply {
        Ok(p) if p.is_empty() || p == b"pong" => Ok(()),
        Ok(_) => Err("strange ping response".into()),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const TICK: Duration = Duration::from_millis(20);

    #[tokio::test]
    async fn pings_each_interval_until_one_fails() {
        let n = Arc::new(AtomicUsize::new(0));
        let counter = n.clone();
        let why = run(TICK, TICK, move || {
            let seen = counter.fetch_add(1, Ordering::SeqCst) + 1;
            async move {
                if seen < 3 {
                    Ok(())
                } else {
                    Err("boom".to_string())
                }
            }
        })
        .await;
        assert_eq!(why, "boom");
        assert_eq!(n.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn a_ping_that_never_returns_times_out() {
        let why = run(TICK, TICK, std::future::pending::<Result<(), String>>).await;
        assert_eq!(why, "ping timeout");
    }

    #[test]
    fn only_empty_or_pong_replies_pass() {
        let reply = |p: &[u8]| Ok::<_, String>(p.to_vec());
        assert!(check_pong(reply(b"")).is_ok());
        assert!(check_pong(reply(b"pong")).is_ok());
        assert_eq!(
            check_pong(reply(b"nope")).unwrap_err(),
            "strange ping response"
        );
        assert_eq!(check_pong(Err::<Vec<u8>, _>("gone")).unwrap_err(), "gone");
    }
}
