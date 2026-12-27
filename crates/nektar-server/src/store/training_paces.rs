//! How long trainings take, by those there were: a pod to begin, a training to load, and a step.

use rusqlite::Row;
use serde::Serialize;

use super::{Result, Store};

/// How many of the latest trainings are gone by.
const LATEST: u32 = 40;
/// A speed is measured over so many steps, and so long, at least.
const LEAST_STEPS: u32 = 5;
const LEAST_MS: i64 = 60_000;
/// Longer than this from the last word of a training to its end, in ms, and Nektar was off when it
/// ended: when that was isn't known.
const UNSEEN_MS: i64 = 10 * 60_000;

/// How long trainings take on a GPU, by the latest of them: on the pod there is, by those on it
/// where they say.
#[derive(Clone, Debug, Default, PartialEq, Serialize, ts_rs::TS)]
pub struct TrainingPace {
    /// RunPod's id for it
    pub gpu: String,
    /// from asking for a pod to the first step of its first training, in ms
    pub start_ms: Option<f64>,
    /// from the start of a later training to its first step, in ms
    pub load_ms: Option<f64>,
    /// a step, its samples and checkpoints counted in, in ms
    pub step_ms: Option<f64>,
}

/// A training that began on a pod.
struct Trained {
    pod: String,
    gpu: String,
    /// when its pod was asked for
    asked: i64,
    /// its pod is there still
    live: bool,
    done: bool,
    started: i64,
    changed: i64,
    ended: Option<i64>,
    /// when it was first seen past step 0, and at which
    first: Option<(i64, u32)>,
    step: u32,
}

impl Trained {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        let started = row.get(5)?;
        let first_at: Option<i64> = row.get(8)?;
        Ok(Self {
            pod: row.get(0)?,
            gpu: row.get(1)?,
            asked: row.get(2)?,
            live: row.get(3)?,
            done: row.get(4)?,
            started,
            changed: row.get::<_, Option<i64>>(6)?.unwrap_or(started),
            ended: row.get(7)?,
            first: first_at.zip(row.get(9)?),
            step: row.get(10)?,
        })
    }

    /// When it was at its last step, as far as that was seen.
    fn until(&self) -> Option<i64> {
        match self.ended.filter(|_| self.done) {
            // its step is the last one, which it came to at its end
            Some(ended) => (ended - self.changed <= UNSEEN_MS).then_some(ended),
            None => Some(self.changed),
        }
    }

    /// The time and the steps its speed is measured by.
    fn measured(&self) -> Option<(f64, u32)> {
        let (at, from) = self.first?;
        let (ms, steps) = (self.until()? - at, self.step.checked_sub(from)?);
        (steps >= LEAST_STEPS && ms >= LEAST_MS).then(|| (as_f64(ms), steps))
    }

    /// When it began to train: before it was first seen to, by the steps it had made by then. They
    /// are many when Nektar was off, or older than this measure.
    fn began(&self) -> Option<f64> {
        let (at, from) = self.first?;
        let (ms, steps) = self.measured()?;
        let made = ms / f64::from(steps) * f64::from(from);
        Some((as_f64(at) - made).max(as_f64(self.started)))
    }

    /// The same, for one trained before its first step was kept: its loading is counted in.
    fn measured_whole(&self) -> Option<(f64, u32)> {
        let whole = self.first.is_none() && self.done && self.step > 0;
        whole.then_some((as_f64(self.until()? - self.started), self.step))
    }
}

impl Store {
    pub fn training_paces(&self) -> Result<Vec<TrainingPace>> {
        let latest: Vec<Trained> = self
            .connect()?
            .prepare(
                "SELECT t.pod, p.gpu, p.created, p.state <> 'gone', t.state = 'done', t.started,
                     t.changed, t.ended, t.first_at, t.first_step, t.step
                 FROM trainings t JOIN pods p ON p.name = t.pod
                 WHERE t.started IS NOT NULL ORDER BY t.started DESC, t.rowid DESC LIMIT ?1",
            )?
            .query_map([LATEST], Trained::from_row)?
            .collect::<rusqlite::Result<_>>()?;
        let mut paces: Vec<TrainingPace> = Vec::new();
        for trained in &latest {
            if !paces.iter().any(|pace| pace.gpu == trained.gpu) {
                let on: Vec<&Trained> = latest.iter().filter(|t| t.gpu == trained.gpu).collect();
                paces.push(pace(&trained.gpu, &on));
            }
        }
        Ok(paces)
    }

    /// Whether a pod has come to a step of any training.
    pub fn pod_has_trained(&self, pod: &str) -> Result<bool> {
        Ok(self.connect()?.query_row(
            "SELECT EXISTS (SELECT 1 FROM trainings WHERE pod = ?1 AND step > 0)",
            [pod],
            |row| row.get(0),
        )?)
    }
}

/// How long trainings take on a GPU, by those `on` it, the latest first.
fn pace(gpu: &str, on: &[&Trained]) -> TrainingPace {
    // the one that runs, or the one before it until that can be told
    let now = on.iter().filter(|t| t.live).find_map(|t| t.measured());
    let measured = || by_step(on.iter().filter_map(|t| t.measured()));
    let whole = || by_step(on.iter().filter_map(|t| t.measured_whole()));

    let is_first = |t: &Trained| {
        !on.iter()
            .any(|o| o.pod == t.pod && o.started < t.started && o.step > 0)
    };
    let (first, later): (Vec<&Trained>, Vec<&Trained>) = on.iter().partition(|t| is_first(t));
    let loading = |of: &[&Trained]| {
        mean(
            of.iter()
                .filter_map(|t| Some(t.began()? - as_f64(t.started))),
        )
    };
    let start = first.iter().filter_map(|t| {
        let began = t
            .began()
            .or_else(|| t.first.is_none().then(|| as_f64(t.started)))?;
        Some(began - as_f64(t.asked))
    });
    TrainingPace {
        gpu: gpu.to_owned(),
        start_ms: mean(start),
        // a pod's first training downloads the model too: the most it may be, till one is seen
        load_ms: loading(&later).or_else(|| loading(&first)),
        step_ms: now
            .and_then(|one| by_step([one].into_iter()))
            .or_else(measured)
            .or_else(whole),
    }
}

/// The time of a step, of all the steps.
fn by_step(measured: impl Iterator<Item = (f64, u32)>) -> Option<f64> {
    let (ms, steps) = measured.fold((0.0, 0.0), |(ms, steps), (more, n)| {
        (ms + more, steps + f64::from(n))
    });
    (steps > 0.0 && ms > 0.0).then_some(ms / steps)
}

fn mean(all: impl Iterator<Item = f64>) -> Option<f64> {
    let (sum, n) = all.fold((0.0, 0.0), |(sum, n), one| (sum + one, n + 1.0));
    (n > 0.0).then_some(sum / n)
}

#[expect(
    clippy::cast_precision_loss,
    reason = "milliseconds far below what a double counts exactly"
)]
fn as_f64(ms: i64) -> f64 {
    ms as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: i64 = 60_000;

    /// One done on `pod`, which was asked for at 0: `load` minutes to its first step, and then a
    /// thousand of 3 s.
    fn done(pod: &str, started: i64, load: i64) -> Trained {
        let first = (started + load) * MINUTE;
        Trained {
            pod: pod.to_owned(),
            gpu: "gpu".to_owned(),
            asked: 0,
            live: false,
            done: true,
            started: started * MINUTE,
            changed: first + 999 * 3000,
            ended: Some(first + 999 * 3000),
            first: Some((first, 1)),
            step: 1000,
        }
    }

    fn of(on: &[&Trained]) -> (Option<i64>, Option<i64>, Option<i64>) {
        let pace = pace("gpu", on);
        #[expect(clippy::cast_possible_truncation, reason = "small numbers")]
        let whole = |ms: Option<f64>| ms.map(|ms| ms.round() as i64);
        (
            whole(pace.start_ms),
            whole(pace.load_ms),
            whole(pace.step_ms),
        )
    }

    #[test]
    fn loading_is_told_apart_from_the_steps() {
        let (first, later) = (done("a", 4, 8), done("a", 70, 2));
        // the 3 s of the step it was first seen at aren't loading
        let start = 12 * MINUTE - 3000;
        assert_eq!(
            of(&[&later, &first]),
            (Some(start), Some(2 * MINUTE - 3000), Some(3000))
        );
        // the first one's loading, with the download, is the most it may be
        assert_eq!(of(&[&first]).1, Some(8 * MINUTE - 3000));
    }

    #[test]
    fn a_pod_there_is_goes_by_its_own_latest_training_that_says() {
        let before = done("a", 4, 8);
        let mut on = done("b", 100, 2);
        (on.live, on.done, on.ended) = (true, false, None);
        let at = on.first.unwrap().0;
        // too soon to tell, right after a long loading
        (on.step, on.changed) = (6, at + 5 * 9000);
        assert_eq!(of(&[&on, &before]).2, Some(3000));
        (on.step, on.changed) = (101, at + 100 * 9000);
        assert_eq!(of(&[&on, &before]).2, Some(9000));
        // it still is, for the next one there
        let mut next = done("b", 200, 2);
        (next.live, next.done, next.ended) = (true, false, None);
        (next.first, next.step) = (None, 0);
        assert_eq!(of(&[&next, &on, &before]).2, Some(9000));
    }

    #[test]
    fn what_nektar_didn_t_see_isn_t_measured() {
        // off as it ended
        let mut off = done("a", 4, 8);
        off.ended = off.ended.map(|at| at + 600 * MINUTE);
        assert_eq!(of(&[&off]), (None, None, None));
        // off as it began: first seen at step 501, 25 minutes in
        let mut late = done("a", 4, 8);
        late.first = Some((12 * MINUTE + 500 * 3000, 501));
        assert_eq!(
            of(&[&late]),
            (
                Some(12 * MINUTE - 3000),
                Some(8 * MINUTE - 3000),
                Some(3000)
            )
        );
    }

    #[test]
    fn those_from_before_say_what_they_can() {
        let mut old = done("a", 4, 0);
        old.first = None;
        (old.changed, old.ended) = (64 * MINUTE, Some(64 * MINUTE));
        assert_eq!(of(&[&old]), (Some(4 * MINUTE), None, Some(3600)));
        // and nothing beside one that says more
        let new = done("b", 4, 8);
        assert_eq!(of(&[&new, &old]).2, Some(3000));
    }
}
