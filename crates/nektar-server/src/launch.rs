//! The work the server starts as it launches and leaves to itself, while it answers. Nobody waits
//! for it, so when it panics the log says what is no longer done; and what is done now and then is
//! done the next time all the same.

use std::any::Any;
use std::panic::AssertUnwindSafe;
use std::time::Duration;

use futures_util::FutureExt;
use tokio::task::JoinHandle;

/// Does `work` beside the rest. `what` is what the log says broke off, should it panic.
pub(crate) fn once(
    what: &'static str,
    work: impl Future<Output = ()> + Send + 'static,
) -> JoinHandle<()> {
    tokio::spawn(watched(what, work))
}

/// As [`once`], for work that blocks its thread.
pub(crate) fn once_blocking(
    what: &'static str,
    work: impl FnOnce() + Send + 'static,
) -> JoinHandle<()> {
    once(what, async move {
        if let Err(error) = tokio::task::spawn_blocking(work).await
            && let Ok(panic) = error.try_into_panic()
        {
            std::panic::resume_unwind(panic);
        }
    })
}

/// Does what `step` gives at once, and again each time `every` has gone by, as long as the server
/// runs.
pub(crate) fn again_and_again<Step>(
    what: &'static str,
    every: Duration,
    mut step: impl FnMut() -> Step + Send + 'static,
) -> JoinHandle<()>
where
    Step: Future<Output = ()> + Send + 'static,
{
    tokio::spawn(async move {
        let mut every = tokio::time::interval(every);
        loop {
            every.tick().await;
            watched(what, step()).await;
        }
    })
}

async fn watched(what: &str, work: impl Future<Output = ()>) {
    if let Err(panic) = AssertUnwindSafe(work).catch_unwind().await {
        tracing::error!("{what} broke off: {}", said(&*panic));
    }
}

/// What a panic said.
pub(crate) fn said(panic: &(dyn Any + Send)) -> &str {
    let text = panic.downcast_ref::<String>().map(String::as_str);
    text.or_else(|| panic.downcast_ref::<&str>().copied())
        .unwrap_or("it didn't say why")
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    use tokio::sync::Notify;

    use super::*;

    #[tokio::test]
    async fn what_is_done_again_and_again_goes_on_after_a_panic() {
        let (times, third) = (Arc::new(AtomicU32::new(0)), Arc::new(Notify::new()));
        let task = again_and_again("the test's work", Duration::from_millis(1), {
            let (times, third) = (times.clone(), third.clone());
            move || {
                let (times, third) = (times.clone(), third.clone());
                async move {
                    match times.fetch_add(1, Ordering::Relaxed) {
                        0 => panic!("for the test"),
                        2 => third.notify_one(),
                        _ => {}
                    }
                }
            }
        });
        let came = tokio::time::timeout(Duration::from_mins(2), third.notified()).await;
        task.abort();
        came.expect("a third time");
    }

    #[tokio::test]
    async fn what_is_done_once_and_panics_is_caught_and_what_it_said_is_known() {
        let broke = once("the test's work", async { panic!("no {} left", 3) });
        assert!(broke.await.is_ok());
        let broke = once_blocking("the test's work", || panic!("for the test"));
        assert!(broke.await.is_ok());
        assert_eq!(said(&"for the test"), "for the test");
        assert_eq!(said(&"no 3 left".to_owned()), "no 3 left");
        assert_eq!(said(&3), "it didn't say why");
    }
}
