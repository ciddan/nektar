//! What is left to train is likely to take and to cost, and whether that is done before the pod's
//! money is spent, as far as it can be told.

use std::sync::Arc;

use super::watch::WRAP_UP;
use crate::App;
use crate::store::{Error, Rental, Training, TrainingPace, TrainingState};

/// Whether trainings asked for in a chat may join the pod without asking the user.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Room {
    /// no pod is rented, nor about to be
    NoPod,
    /// they fit under what the user approved; or it can't be told, and the cap holds all the same
    Joins,
    /// with them it would cost more than the user approved: about so much
    PastCap { cap_usd: u32, cost: f64 },
}

/// What may come besides what is in the queue.
#[derive(Clone, Copy, Debug)]
pub struct More {
    pub trainings: u32,
    /// of all of them
    pub steps: u32,
}

impl More {
    pub const NONE: Self = Self {
        trainings: 0,
        steps: 0,
    };
}

/// How a rental goes on, with all there is to train.
pub struct Outlook {
    /// how long all of it takes from now, in ms; none while no pace is known
    pub takes: Option<i64>,
    /// when all of it is trained
    pub done_at: Option<i64>,
    /// when the pod ends for its cap
    pub ends_at: i64,
    /// what it costs by when all is trained
    pub cost: Option<f64>,
    /// a step of a training on it, in ms
    step_ms: Option<f64>,
    /// dollars an hour
    price: f64,
}

impl Outlook {
    pub fn past_cap(&self) -> bool {
        self.done_at.is_some_and(|done| done > self.ends_at)
    }

    /// What so many steps take, in ms, and cost.
    pub fn of_steps(&self, steps: u32) -> Option<(i64, f64)> {
        let takes = whole(self.step_ms? * f64::from(steps));
        Some((takes, self.price * hours(takes)))
    }
}

/// How an open rental goes on, with `more` besides what is in the queue.
pub async fn outlook(app: &Arc<App>, rental: &Rental, more: More) -> Result<Outlook, Error> {
    let now = app.clock.now_ms();
    let first = rental.approved.gpus.first();
    let (gpu, price) = match (rental.live(), first) {
        (Some(pod), _) => (pod.gpu.clone(), pod.price),
        (None, Some(gpu)) => (gpu.id.clone(), gpu.price),
        (None, None) => (String::new(), 0.0),
    };
    let on = rental.live().map(|pod| pod.name.clone());
    let (live, paces, trained) = app
        .store
        .run(move |store| {
            let trained = on.map(|pod| store.pod_has_trained(&pod)).transpose()?;
            Ok((
                store.trainings_live()?,
                store.training_paces()?,
                trained.unwrap_or_default(),
            ))
        })
        .await?;
    let pace = paces.into_iter().find(|pace| pace.gpu == gpu);
    let pace = pace.unwrap_or_default();
    // a pod that hasn't come to a step yet is still beginning, since it was asked for
    let begins = (!trained).then(|| rental.live().map_or(0, |pod| now - pod.created));
    let takes = takes(&pace, &live, more, begins, now);
    Ok(Outlook {
        takes,
        done_at: takes.map(|takes| now.saturating_add(takes)),
        ends_at: rental.cap_reached(price, now).saturating_sub(WRAP_UP),
        cost: takes.map(|takes| rental.spent(now) + price * hours(takes.saturating_add(WRAP_UP))),
        step_ms: pace.step_ms,
        price,
    })
}

/// How long the `live` trainings and `more` take from now: their steps, and the time each takes to
/// load before its first. `begins`: how long ago a pod was asked for that has yet to come to its
/// first step, which takes longer.
fn takes(
    pace: &TrainingPace,
    live: &[Training],
    more: More,
    begins: Option<i64>,
    now: i64,
) -> Option<i64> {
    let step_ms = pace.step_ms?;
    let left = live.iter().map(|t| t.steps.saturating_sub(t.step));
    let steps = left.fold(more.steps, u32::saturating_add);
    let load = whole(pace.load_ms.unwrap_or_default());
    let to_load: Vec<&Training> = live.iter().filter(|t| t.step == 0).collect();
    let n = i64::try_from(to_load.len()).unwrap_or(i64::MAX);
    let n = n.saturating_add(i64::from(more.trainings));
    let loads = match begins {
        _ if n == 0 => 0,
        Some(ago) => {
            let start = whole(pace.start_ms.unwrap_or_default());
            (start - ago)
                .max(0)
                .saturating_add(load.saturating_mul(n - 1))
        }
        None => {
            let runs = to_load.iter().find(|t| t.state == TrainingState::Training);
            let past = runs.and_then(|t| t.started).map_or(0, |at| now - at);
            load.saturating_mul(n).saturating_sub(past.clamp(0, load))
        }
    };
    Some(whole(step_ms * f64::from(steps)).saturating_add(loads))
}

/// Whether `more` trainings may join the pod there is.
pub async fn room_for(app: &Arc<App>, more: More) -> Result<Room, Error> {
    let latest = app.store.run(|store| store.latest_rental()).await?;
    let Some(rental) = latest.filter(|rental| rental.closed.is_none()) else {
        return Ok(Room::NoPod);
    };
    let outlook = outlook(app, &rental, more).await?;
    Ok(match outlook.cost {
        Some(cost) if outlook.past_cap() => Room::PastCap {
            cap_usd: rental.approved.cap_usd,
            cost,
        },
        _ => Room::Joins,
    })
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "a float cast to an integer saturates, and a time past the end is far enough"
)]
fn whole(ms: f64) -> i64 {
    ms as i64
}

#[expect(
    clippy::cast_precision_loss,
    reason = "milliseconds far below what a double counts exactly"
)]
pub fn hours(ms: i64) -> f64 {
    ms as f64 / 3_600_000.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Files;

    const MINUTE: i64 = 60_000;

    fn training(state: TrainingState, step: u32) -> Training {
        Training {
            id: String::new(),
            name: String::new(),
            state,
            model: None,
            pictures: 1,
            excluded: 0,
            steps: 1000,
            step,
            info: String::new(),
            job: None,
            created: 0,
            started: None,
            changed: None,
            ended: None,
            stop: false,
            why: None,
            ask: None,
            run: 1,
            files: Files::Some,
            keep_optimizer: false,
            loras: 0,
            samples: 0,
            bytes: 0,
        }
    }

    #[test]
    fn each_training_loads_once_and_a_pod_begins_once() {
        // 15 minutes to begin, 2 to load, 50 for a thousand steps
        let pace = TrainingPace {
            gpu: "gpu".to_owned(),
            start_ms: Some(900_000.0),
            load_ms: Some(120_000.0),
            step_ms: Some(3000.0),
        };
        let left = |live: &[Training], more, begins| {
            takes(&pace, live, more, begins, 100 * MINUTE).map(|ms| ms / MINUTE)
        };
        let two = More {
            trainings: 2,
            steps: 2000,
        };
        assert_eq!(left(&[], More::NONE, None), Some(0));
        assert_eq!(left(&[], two, Some(0)), Some(15 + 2 + 100));
        let queued = training(TrainingState::Queued, 0);
        assert_eq!(
            left(std::slice::from_ref(&queued), two, Some(5 * MINUTE)),
            Some(10 + 4 + 150)
        );
        // it takes longer than others did
        assert_eq!(
            left(std::slice::from_ref(&queued), More::NONE, Some(99 * MINUTE)),
            Some(50)
        );
        // half of one is done, which loads no more
        let runs = training(TrainingState::Training, 500);
        assert_eq!(
            left(&[runs, queued.clone()], More::NONE, None),
            Some(25 + 52)
        );
        // one is a minute into its loading
        let mut loads = training(TrainingState::Training, 0);
        loads.started = Some(99 * MINUTE);
        assert_eq!(left(&[loads, queued], More::NONE, None), Some(51 + 52));
        assert_eq!(takes(&TrainingPace::default(), &[], two, None, 0), None);
    }
}
