//! How the tests wait: for the thing a test is about, never for a while. A test that waits for
//! something asks for it with [`eventually`]. One that checks that nothing happens asks a stand-in
//! what it saw, once something else says that it would have by then; where nothing can say so,
//! there are [`never_within`] and [`comes_to_rest`].

use std::fmt::{Debug, Display};
use std::panic::Location;
use std::time::Duration;

use tokio::time::{sleep, timeout};

/// How long a test waits for anything before it fails: far longer than the slowest machine takes,
/// so that only what never comes runs into it. One for all, so there is nothing to tune.
pub const PATIENCE: Duration = Duration::from_mins(2);

/// How long between two looks.
const BETWEEN: Duration = Duration::from_millis(10);

/// What a look came to: what was waited for, or not yet, with what there was instead.
pub trait Look {
    type Found;
    fn found(self) -> Result<Self::Found, String>;
}

impl Look for bool {
    type Found = ();
    fn found(self) -> Result<(), String> {
        self.then_some(()).ok_or_else(String::new)
    }
}

impl<T> Look for Option<T> {
    type Found = T;
    fn found(self) -> Result<T, String> {
        self.ok_or_else(String::new)
    }
}

/// The error is what there was instead, for the message of a test that fails.
impl<T, E: Display> Look for Result<T, E> {
    type Found = T;
    fn found(self) -> Result<T, String> {
        self.map_err(|instead| instead.to_string())
    }
}

/// A look at `value`, which is what is waited for if it `is`, and is told of if it never was.
pub fn found_if<T>(is: bool, value: T) -> Result<T, T> {
    if is { Ok(value) } else { Err(value) }
}

/// Looks again and again until `look` finds `what`, and answers what it found. The test fails
/// when it hasn't within [`PATIENCE`], also when the look itself is what never ends.
#[track_caller]
pub fn eventually<L: Look>(
    what: impl Display,
    look: impl AsyncFnMut() -> L,
) -> impl Future<Output = L::Found> {
    found_within(PATIENCE, Location::caller(), what, look)
}

async fn found_within<L: Look>(
    patience: Duration,
    asked: &Location<'_>,
    what: impl Display,
    mut look: impl AsyncFnMut() -> L,
) -> L::Found {
    let mut instead = String::new();
    let looking = async {
        loop {
            match look().await.found() {
                Ok(found) => return found,
                Err(now) => instead = now,
            }
            sleep(BETWEEN).await;
        }
    };
    let found = timeout(patience, looking).await;
    found.unwrap_or_else(|_| {
        let last = if instead.is_empty() { "" } else { "; last: " };
        panic!("{asked}: waited {patience:?}, and never: {what}{last}{instead}")
    })
}

/// What `work` answers, which is to end by itself: an answer to its end, a page followed. The test
/// fails when it hasn't within [`PATIENCE`].
#[track_caller]
pub fn in_time<T>(what: impl Display, work: impl Future<Output = T>) -> impl Future<Output = T> {
    ends_within(PATIENCE, Location::caller(), what, work)
}

async fn ends_within<T>(
    patience: Duration,
    asked: &Location<'_>,
    what: impl Display,
    work: impl Future<Output = T>,
) -> T {
    let ended = timeout(patience, work).await;
    ended.unwrap_or_else(|_| panic!("{asked}: waited {patience:?}, and it never ended: {what}"))
}

/// Checks that `it_did` doesn't come true within `time`. For what leaves no sign when it doesn't
/// happen, and only that: a slow machine can make this miss something, never fail for nothing.
#[track_caller]
pub fn never_within(
    what: impl Display,
    time: Duration,
    mut it_did: impl AsyncFnMut() -> bool,
) -> impl Future<Output = ()> {
    let asked = Location::caller();
    async move {
        let looking = async {
            while !it_did().await {
                sleep(BETWEEN).await;
            }
        };
        let happened = timeout(time, looking).await.is_ok();
        assert!(!happened, "{asked}: it happened: {what}");
    }
}

/// Waits until what `look` sees has stayed the same for `still`, and answers it. The test fails
/// when it goes on changing for [`PATIENCE`]. For what is to stop, when nothing says that it has.
#[track_caller]
pub fn comes_to_rest<T: PartialEq + Debug>(
    what: impl Display,
    still: Duration,
    look: impl AsyncFnMut() -> T,
) -> impl Future<Output = T> {
    rests_within(PATIENCE, Location::caller(), what, still, look)
}

async fn rests_within<T: PartialEq + Debug>(
    patience: Duration,
    asked: &Location<'_>,
    what: impl Display,
    still: Duration,
    mut look: impl AsyncFnMut() -> T,
) -> T {
    let mut last = look().await;
    let resting = async {
        // counted in looks, each of which the server and the stand-ins had their turn before: a
        // machine that stood still meanwhile hasn't shown anything at rest
        let looks = still.as_millis() / BETWEEN.as_millis();
        let mut same = 0;
        while same < looks {
            sleep(BETWEEN).await;
            let now = look().await;
            same = if now == last { same + 1 } else { 0 };
            last = now;
        }
    };
    let rested = timeout(patience, resting).await.is_ok();
    assert!(
        rested,
        "{asked}: waited {patience:?}, and it never came to rest: {what}; last: {last:?}"
    );
    last
}

const SOON: Duration = Duration::from_millis(60);

#[tokio::test]
async fn what_is_waited_for_is_answered_once_it_is_there() {
    let mut looks = 0;
    let found = eventually("the third look", async || {
        looks += 1;
        (looks == 3).then_some("here")
    })
    .await;
    assert_eq!((found, looks), ("here", 3));
}

#[tokio::test]
#[should_panic(expected = "waited 60ms, and never: a second pod; last: 1 pod")]
async fn what_never_comes_is_named_with_what_there_was_instead() {
    let look = async || Err::<(), _>("1 pod");
    found_within(SOON, Location::caller(), "a second pod", look).await;
}

#[tokio::test]
#[should_panic(expected = "and never: an answer")]
async fn a_look_that_never_ends_fails_too() {
    let look = async || std::future::pending::<bool>().await;
    found_within(SOON, Location::caller(), "an answer", look).await;
}

#[tokio::test]
#[should_panic(expected = "waited 60ms, and it never ended: the reply")]
async fn what_never_ends_is_named() {
    let reply = std::future::pending::<()>();
    ends_within(SOON, Location::caller(), "the reply", reply).await;
}

#[tokio::test]
#[should_panic(expected = "it happened: a third look")]
async fn what_was_not_to_happen_fails_when_it_does() {
    let mut looks = 0;
    never_within("a third look", PATIENCE, async || {
        looks += 1;
        looks == 3
    })
    .await;
}

#[tokio::test]
async fn what_stops_changing_is_at_rest() {
    let mut looks = 0;
    let rested = comes_to_rest("the count", SOON, async || {
        looks += 1;
        looks.min(5)
    })
    .await;
    assert_eq!(rested, 5);
}

#[tokio::test]
#[should_panic(expected = "never came to rest: the count; last: ")]
async fn what_goes_on_changing_is_never_at_rest() {
    let mut looks = 0;
    let look = async || {
        looks += 1;
        looks
    };
    rests_within(SOON * 2, Location::caller(), "the count", SOON, look).await;
}
