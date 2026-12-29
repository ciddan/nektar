//! Programs this server runs that must be kept to a limit, or stopped with all they start: the
//! containers packages are installed in (fetch.rs), git (repos.rs), `flm pull` (pulls.rs) and
//! the servers (supervisor.rs).

use std::io;
use std::process::ExitStatus;
use std::time::{Duration, Instant};

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Child;

/// How many times as long as a look took the next one is waited for: looks take a fifth of the
/// time at most, however much there is to measure.
const REST: u32 = 4;
/// The longest a look is put off for it: what is written past a limit meanwhile stays small.
const REST_MOST: Duration = Duration::from_secs(2);

/// Signals the process group `group`, if there can be one.
pub fn signal_group(group: i32, signal: i32) {
    if group <= 0 {
        return;
    }
    // SAFETY: killpg only sends a signal. A group that has already gone answers ESRCH.
    unsafe {
        libc::killpg(group, signal);
    }
}

/// Reads a stream to its end, keeping at most `most` bytes of it.
pub async fn read_at_most(mut stream: impl AsyncRead + Unpin, most: usize) -> Vec<u8> {
    let mut kept = Vec::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        match stream.read(&mut buffer).await {
            Ok(0) | Err(_) => return kept,
            Ok(n) => {
                let room = most.saturating_sub(kept.len());
                kept.extend_from_slice(&buffer[..n.min(room)]);
            }
        }
    }
}

/// Follows a child that has a time limit, and whose doings are looked at while it runs.
pub struct Watch {
    /// how often to look, when a look takes no time to speak of
    every: Duration,
    started: Instant,
    limit: Duration,
    /// when the last look began
    looked: Option<Instant>,
}

/// What a [`Watch`] waited for.
#[derive(Debug)]
pub enum Next {
    Ended(io::Result<ExitStatus>),
    /// its time is up: it still runs
    OutOfTime,
    /// it runs, and it is time to look at what it does
    Look,
}

impl Watch {
    /// Of a child that may take `limit` since `started`, looked at `every` so often.
    pub fn new(every: Duration, started: Instant, limit: Duration) -> Self {
        Watch {
            every,
            started,
            limit,
            looked: None,
        }
    }

    /// Waits until `child` ends, or it is time to look at it again. What passes until this is
    /// asked the next time is the look.
    pub async fn next(&mut self, child: &mut Child) -> Next {
        let took = self
            .looked
            .map_or(Duration::ZERO, |looked| looked.elapsed());
        tokio::select! {
            status = child.wait() => return Next::Ended(status),
            () = tokio::time::sleep(self.rest(took, self.started.elapsed())) => {}
        }
        if self.started.elapsed() > self.limit {
            return Next::OutOfTime;
        }
        self.looked = Some(Instant::now());
        Next::Look
    }
    /// How long to wait for the next look, when the last `took` so long and the child has run
    /// for `so_far`: until its time is up at most.
    fn rest(&self, took: Duration, so_far: Duration) -> Duration {
        let rest = (took * REST).min(REST_MOST);
        let left = self.limit.saturating_sub(so_far);
        rest.min(left).max(self.every)
    }
}

#[cfg(test)]
mod tests {
    use std::process::Stdio;

    use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
    use tokio::process::Command;

    use super::*;

    fn sh(script: &str) -> Command {
        let mut command = Command::new("sh");
        command
            .args(["-c", script])
            .stdout(Stdio::piped())
            .kill_on_drop(true);
        command
    }

    #[tokio::test]
    async fn a_child_is_looked_at_until_it_ends_or_its_time_is_up() {
        let every = Duration::from_millis(1);
        let limit = Duration::from_millis(100);
        let mut child = sh("exec sleep 60").spawn().unwrap();
        let started = Instant::now();
        let mut watch = Watch::new(every, started, limit);
        let mut looks = 0;
        loop {
            match watch.next(&mut child).await {
                Next::Look => looks += 1,
                Next::OutOfTime => break,
                Next::Ended(status) => panic!("it ended: {status:?}"),
            }
        }
        assert!(looks > 0 && started.elapsed() > limit);

        let mut child = sh("exit 3").spawn().unwrap();
        let mut watch = Watch::new(Duration::from_secs(60), started, Duration::from_secs(600));
        let Next::Ended(Ok(status)) = watch.next(&mut child).await else {
            panic!("it goes on");
        };
        assert_eq!(status.code(), Some(3));
    }

    #[test]
    fn a_long_look_puts_off_the_next_one_but_not_the_end_of_its_time() {
        let ms = Duration::from_millis;
        let watch = Watch::new(ms(250), Instant::now(), ms(10_000));
        for (took, so_far, rest) in [
            (0, 0, 250),
            // four times as long as it took
            (50, 0, 250),
            (100, 0, 400),
            // two seconds at most
            (900, 0, 2000),
            // no longer than it has left
            (900, 9_000, 1000),
            (900, 9_900, 250),
            (900, 20_000, 250),
        ] {
            assert_eq!(
                watch.rest(ms(took), ms(so_far)),
                ms(rest),
                "{took} {so_far}"
            );
        }
    }

    #[tokio::test]
    async fn a_look_counts_from_when_it_was_time_for_it() {
        let mut child = sh("exec sleep 60").spawn().unwrap();
        let mut watch = Watch::new(Duration::ZERO, Instant::now(), Duration::from_secs(600));
        assert!(matches!(watch.next(&mut child).await, Next::Look));
        tokio::time::sleep(Duration::from_millis(20)).await;
        let rested = Instant::now();
        assert!(matches!(watch.next(&mut child).await, Next::Look));
        assert!(rested.elapsed() >= Duration::from_millis(80));
    }

    #[tokio::test]
    async fn a_signal_reaches_what_a_child_started_too() {
        let mut child = sh("sleep 60 & echo started; wait")
            .process_group(0)
            .spawn()
            .unwrap();
        let mut said = BufReader::new(child.stdout.take().unwrap());
        said.read_line(&mut String::new()).await.unwrap();
        signal_group(i32::try_from(child.id().unwrap()).unwrap(), libc::SIGKILL);
        // its output ends once nobody has it: neither it nor what it started
        let mut rest = Vec::new();
        let ended = said.read_to_end(&mut rest);
        tokio::time::timeout(Duration::from_secs(20), ended)
            .await
            .expect("both are gone")
            .unwrap();
    }
}
