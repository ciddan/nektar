//! That the pods are tended whatever goes wrong. A pod no one tends goes on costing money, so a
//! step that panics is one that failed, and the next comes all the same.

use std::any::Any;
use std::collections::HashSet;
use std::panic::AssertUnwindSafe;
use std::time::Duration;

use futures_util::FutureExt;

use super::Pods;
use crate::store::Error;

/// Takes one `step` after another, and `tell`s after each. A step answers whether there is more
/// to tend: the next comes `every` so often while there is, else only once nudged.
pub(super) async fn tend_on<Step, Told>(
    pods: &Pods,
    every: Duration,
    mut step: impl FnMut() -> Step,
    mut tell: impl FnMut() -> Told,
) where
    Step: Future<Output = Result<bool, Error>>,
    Told: Future<Output = Result<(), Error>>,
{
    let (mut steps, mut notes) = (Panics::default(), Panics::default());
    let mut untold = None;
    loop {
        let more = match steps.outcome(step()).await {
            Ok(more) => more,
            Err(why) => {
                pods.trouble(Some(why));
                true
            }
        };
        let failed = notes.outcome(tell()).await.err();
        if let Some(why) = failed.as_ref().filter(|_| failed != untold) {
            tracing::warn!("the notes of trainings: {why}");
        }
        untold = failed;
        if more {
            tokio::select! {
                () = tokio::time::sleep(every) => {}
                () = pods.wake.notified() => {}
            }
        } else {
            pods.trouble(None);
            pods.wake.notified().await;
        }
    }
}

/// What the panics since a step last succeeded said: each goes to the log once, not at every
/// step for as long as they go on.
#[derive(Default)]
struct Panics(HashSet<String>);

impl Panics {
    /// What `step` came to, or why it came to nothing.
    async fn outcome<T>(
        &mut self,
        step: impl Future<Output = Result<T, Error>>,
    ) -> Result<T, String> {
        match AssertUnwindSafe(step).catch_unwind().await {
            Ok(Ok(done)) => {
                self.0.clear();
                Ok(done)
            }
            Ok(Err(error)) => Err(format!("The data store failed: {error}")),
            Err(panic) => {
                if let Some(line) = self.line(&*panic) {
                    tracing::error!("{line}");
                }
                Err("Nektar failed while tending the pod, and tries again.".to_owned())
            }
        }
    }

    /// What the log is to say of a `panic`, given what it carried; none when it has said it.
    fn line(&mut self, panic: &(dyn Any + Send)) -> Option<String> {
        let text = panic.downcast_ref::<String>().map(String::as_str);
        let said = text
            .or_else(|| panic.downcast_ref::<&str>().copied())
            .unwrap_or("it didn't say why");
        let new = self.0.insert(said.to_owned());
        new.then(|| format!("a step of tending the pods panicked: {said}"))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use tokio::sync::Notify;

    use super::*;

    #[tokio::test]
    async fn a_step_comes_to_what_it_did_or_to_why_it_failed() {
        let mut panics = Panics::default();
        assert_eq!(panics.outcome(async { Ok(1) }).await, Ok(1));
        let failed = panics.outcome::<()>(async { Err(Error::Missing("No pod.")) });
        let failed = failed.await.unwrap_err();
        assert!(failed.starts_with("The data store failed: "), "{failed}");
        let broken = panics.outcome::<()>(async { panic!("for the test") });
        let broken = broken.await.unwrap_err();
        assert!(broken.starts_with("Nektar failed"), "{broken}");
    }

    #[tokio::test]
    async fn a_panic_is_logged_with_its_message_once_until_a_step_succeeds() {
        let mut panics = Panics::default();
        let line = |said: &str| Some(format!("a step of tending the pods panicked: {said}"));
        assert_eq!(panics.line(&"no such pod"), line("no such pod"));
        assert_eq!(panics.line(&"no such pod".to_owned()), None);
        assert_eq!(panics.line(&"no 3 pods".to_owned()), line("no 3 pods"));
        assert_eq!(panics.line(&"no such pod"), None);
        assert_eq!(panics.line(&3), line("it didn't say why"));
        // a store that fails isn't a step that succeeds
        let failed = panics.outcome::<()>(async { Err(Error::Missing("No pod.")) });
        failed.await.unwrap_err();
        assert_eq!(panics.line(&"no such pod"), None);
        panics.outcome(async { Ok(()) }).await.unwrap();
        assert_eq!(panics.line(&"no such pod"), line("no such pod"));
        // and one that panics is noted as it is caught
        let broken = panics.outcome::<()>(async { panic!("no {} pods", 4) });
        broken.await.unwrap_err();
        assert_eq!(panics.line(&"no 4 pods"), None);
    }

    #[tokio::test]
    async fn the_pods_are_tended_on_after_steps_that_panic() {
        let pods = Pods::default();
        let (steps, tells, tended) = (Cell::new(0), Cell::new(0), Notify::new());
        let count = |of: &Cell<u32>| of.replace(of.get() + 1) + 1;
        let step = || async {
            if count(&steps) <= 2 {
                panic!("for the test");
            }
            Ok(true)
        };
        let tell = || async {
            match count(&tells) {
                1 => panic!("for the test"),
                4 => tended.notify_one(),
                _ => {}
            }
            Ok(())
        };
        let ended = tokio::time::timeout(Duration::from_mins(2), async {
            tokio::select! {
                () = tend_on(&pods, Duration::ZERO, step, tell) => {}
                () = tended.notified() => {}
            }
        });
        ended.await.expect("a fourth step");
        assert!(steps.get() >= 4);
        let trouble = pods.seen(None).trouble.expect("what stood in the way");
        assert!(trouble.starts_with("Nektar failed"), "{trouble}");
    }
}
