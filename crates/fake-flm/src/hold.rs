//! A stand-in's answer that waits until the test lets it go: what a test does while it waits is
//! done before it goes on, however long that takes the machine.

use tokio::sync::watch;

/// Held by the test: the stand-in's answer goes on once this is dropped.
#[must_use = "the answer goes on once this is dropped"]
pub struct Hold {
    _held: watch::Sender<()>,
}

/// The stand-in's side of a [`Hold`].
#[derive(Clone)]
pub(crate) struct Held(watch::Receiver<()>);

/// Both sides of a new one.
pub(crate) fn hold() -> (Hold, Held) {
    let (held, wait) = watch::channel(());
    (Hold { _held: held }, Held(wait))
}

impl Held {
    /// Waits until the test lets go.
    pub(crate) async fn let_go(mut self) {
        while self.0.changed().await.is_ok() {}
    }
}
