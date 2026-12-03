//! The start-once, wait-many lifecycle shared by the server and client handles
//! (decision 0004): Go's `Start` / `Wait` pair, with `Wait` callable from several tasks.

use std::sync::atomic::{AtomicBool, Ordering};

use tokio::sync::watch;

/// Whether a handle has started, and how it ended. `E` is why it ended badly.
#[derive(Debug)]
pub struct Lifecycle<E> {
    started: AtomicBool,
    /// `None` until the background task reports how it ended.
    done: watch::Sender<Option<Result<(), E>>>,
}

impl<E: Clone> Default for Lifecycle<E> {
    fn default() -> Self {
        Lifecycle {
            started: AtomicBool::new(false),
            done: watch::Sender::new(None),
        }
    }
}

impl<E: Clone> Lifecycle<E> {
    /// Mark the handle started; `false` if it already was.
    pub fn begin(&self) -> bool {
        !self.started.swap(true, Ordering::SeqCst)
    }

    /// Undo [`Lifecycle::begin`] after a start that failed before anything ran.
    pub fn abandon(&self) {
        self.started.store(false, Ordering::SeqCst);
    }

    /// What the background task reports its end through.
    pub fn finisher(&self) -> Finisher<E> {
        Finisher(self.done.clone())
    }

    /// Wait for the end; `None` if the handle was never started.
    pub async fn wait(&self) -> Option<Result<(), E>> {
        if !self.started.load(Ordering::SeqCst) {
            return None;
        }
        self.ended().await;
        self.done.borrow().clone()
    }

    /// Resolves once the background task has ended (never, if it never starts).
    pub async fn ended(&self) {
        let mut done = self.done.subscribe();
        // `self` holds the sender, so the channel cannot close under us.
        let _ = done.wait_for(Option::is_some).await;
    }
}

/// The background task's end of a [`Lifecycle`].
#[derive(Debug)]
pub struct Finisher<E>(watch::Sender<Option<Result<(), E>>>);

impl<E> Finisher<E> {
    /// Report how the task ended, waking every waiter.
    pub fn finish(self, result: Result<(), E>) {
        self.0.send_replace(Some(result));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn wait_is_none_until_started_then_every_waiter_sees_the_end() {
        let life = Lifecycle::<String>::default();
        assert_eq!(life.wait().await, None);
        assert!(life.begin());
        assert!(!life.begin(), "starts only once");
        let finisher = life.finisher();
        let (a, b, ()) = tokio::join!(life.wait(), life.wait(), async {
            tokio::task::yield_now().await;
            finisher.finish(Err("gone".into()));
        });
        assert_eq!(a, Some(Err("gone".into())));
        assert_eq!(b, a);
    }

    #[tokio::test]
    async fn an_abandoned_start_can_be_retried() {
        let life = Lifecycle::<String>::default();
        assert!(life.begin());
        life.abandon();
        assert_eq!(life.wait().await, None);
        assert!(life.begin());
    }
}
