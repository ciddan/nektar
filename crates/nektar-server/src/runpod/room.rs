//! Whether what waits to be trained is done before the pod's money is spent, as far as that can be
//! told.

use std::sync::Arc;

use super::watch::WRAP_UP;
use crate::App;
use crate::store::{Error, Rental};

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

/// How a rental goes on, with all there is to train.
pub struct Outlook {
    /// when all of it is trained; none while no pace is known
    pub done_at: Option<i64>,
    /// when the pod ends for its cap
    pub ends_at: i64,
    /// what it costs by when all is trained
    pub cost: Option<f64>,
}

impl Outlook {
    pub fn past_cap(&self) -> bool {
        self.done_at.is_some_and(|done| done > self.ends_at)
    }
}

/// How an open rental goes on, with `more` steps besides what is in the queue.
pub async fn outlook(app: &Arc<App>, rental: &Rental, more: u32) -> Result<Outlook, Error> {
    let now = app.clock.now_ms();
    let first = rental.approved.gpus.first();
    let (gpu, price) = match (rental.live(), first) {
        (Some(pod), _) => (pod.gpu.clone(), pod.price),
        (None, Some(gpu)) => (gpu.id.clone(), gpu.price),
        (None, None) => (String::new(), 0.0),
    };
    let measured = app.pods.seen(rental.live().map(|pod| pod.name.as_str()));
    let (live, paces) = app
        .store
        .run(|store| Ok((store.trainings_live()?, store.training_paces()?)))
        .await?;
    let left = live.iter().map(|t| t.steps.saturating_sub(t.step));
    let steps = left.fold(more, u32::saturating_add);
    let before = paces.into_iter().find(|pace| pace.gpu == gpu);
    let takes = measured
        .pace
        .takes(steps)
        .or_else(|| takes(before?.step_ms?, steps));
    Ok(Outlook {
        done_at: takes.map(|takes| now.saturating_add(takes)),
        ends_at: rental.cap_reached(price, now).saturating_sub(WRAP_UP),
        cost: takes.map(|takes| rental.spent(now) + price * hours(takes.saturating_add(WRAP_UP))),
    })
}

/// Whether trainings of so many `steps` in all may join the pod there is.
pub async fn room_for(app: &Arc<App>, steps: u32) -> Result<Room, Error> {
    let latest = app.store.run(|store| store.latest_rental()).await?;
    let Some(rental) = latest.filter(|rental| rental.closed.is_none()) else {
        return Ok(Room::NoPod);
    };
    let outlook = outlook(app, &rental, steps).await?;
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
fn takes(step_ms: f64, steps: u32) -> Option<i64> {
    (step_ms > 0.0).then(|| (step_ms * f64::from(steps)) as i64)
}

#[expect(
    clippy::cast_precision_loss,
    reason = "milliseconds far below what a double counts exactly"
)]
pub fn hours(ms: i64) -> f64 {
    ms as f64 / 3_600_000.0
}
