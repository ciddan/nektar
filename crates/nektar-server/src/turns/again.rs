//! Trying again: a model call that failed for now, as its runner couldn't be reached, was busy
//! or broke off, is made again after a short wait, up to three times more. What it had written
//! is taken back first (reply.rs), so the reply holds only the try that worked. A turn that has
//! worked for minutes isn't lost to a moment's trouble. One that broke off as llama.cpp ran out of
//! memory isn't made again: it would end the same way, after another load (answer.rs).

use std::sync::atomic::Ordering;
use std::time::Duration;

use super::answer::{Stop, Stopped, until_stopped};
use super::{Phase, Turn};

/// The waits before each more try at a call.
pub const WAITS: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(4),
    Duration::from_secs(15),
];

/// The longest wait an API may ask for: with a longer one, the turn ends and says so.
const LONGEST: Duration = Duration::from_mins(1);

/// The tries at one model call.
#[derive(Default)]
pub(super) struct Tries {
    /// how many followed the first
    more: usize,
}

impl Tries {
    /// How long to wait before the call that `failed` is made again, with the usual `waits`; the
    /// error to end with when it isn't: it failed for good, or has had its tries.
    pub(super) fn next(
        &mut self,
        failed: Stopped,
        waits: &[Duration],
    ) -> Result<Duration, Stopped> {
        let Stopped::Unavailable { why, after } = failed else {
            return Err(failed);
        };
        if let Some(after) = after.filter(|after| *after > LONGEST) {
            return Err(Stopped::Failed(format!(
                "{} (it asks to be left alone for {})",
                why.trim_end_matches('.'),
                said(after)
            )));
        }
        let Some(&wait) = waits.get(self.more) else {
            return Err(Stopped::Failed(why));
        };
        self.more += 1;
        // what it asks for, but never at once
        Ok(after.map_or(wait, |after| after.max(waits[0])))
    }
}

/// Waits before another try, which the pages are told; ends early when the user stops the work.
pub(super) async fn wait(turn: &Turn, wait: Duration, stop: &mut Stop) -> Result<(), Stopped> {
    turn.retries.fetch_add(1, Ordering::Relaxed);
    turn.phase(Phase::Retrying);
    until_stopped(stop, tokio::time::sleep(wait)).await
}

/// A wait of more than a minute, in words.
fn said(wait: Duration) -> String {
    let minutes = wait.as_secs().div_ceil(60);
    if minutes < 120 {
        format!("{minutes} minutes")
    } else {
        format!("{} hours", minutes.div_ceil(60))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{Stopped, Tries, WAITS};

    fn busy(after: Option<u64>) -> Stopped {
        Stopped::Unavailable {
            why: "the API is busy.".into(),
            after: after.map(Duration::from_secs),
        }
    }

    fn error(tried: Result<Duration, Stopped>) -> String {
        match tried {
            Err(Stopped::Failed(why)) => why,
            _ => panic!("the call isn't made again"),
        }
    }

    #[test]
    fn a_call_is_made_three_times_more_each_after_a_longer_wait() {
        let mut tries = Tries::default();
        for seconds in [1, 4, 15] {
            let wait = tries.next(busy(None), &WAITS).ok();
            assert_eq!(wait, Some(Duration::from_secs(seconds)));
        }
        assert_eq!(error(tries.next(busy(None), &WAITS)), "the API is busy.");
    }

    #[test]
    fn an_api_says_how_long_to_wait_up_to_a_minute() {
        let mut tries = Tries::default();
        let wait = tries.next(busy(Some(60)), &WAITS).ok();
        assert_eq!(wait, Some(Duration::from_secs(60)));
        // sooner than without its word, but not at once
        let wait = tries.next(busy(Some(2)), &WAITS).ok();
        assert_eq!(wait, Some(Duration::from_secs(2)));
        let wait = tries.next(busy(Some(0)), &WAITS).ok();
        assert_eq!(wait, Some(Duration::from_secs(1)));
        assert_eq!(
            error(tries.next(busy(Some(61)), &WAITS)),
            "the API is busy (it asks to be left alone for 2 minutes)"
        );
        assert_eq!(
            error(tries.next(busy(Some(4 * 3600)), &WAITS)),
            "the API is busy (it asks to be left alone for 4 hours)"
        );
    }

    #[test]
    fn what_failed_for_good_or_was_stopped_isn_t_tried_again() {
        let mut tries = Tries::default();
        let failed = Stopped::Failed("no such model".into());
        assert_eq!(error(tries.next(failed, &WAITS)), "no such model");
        let stopped = tries.next(Stopped::ByUser, &WAITS);
        assert!(matches!(stopped, Err(Stopped::ByUser)));
    }
}
