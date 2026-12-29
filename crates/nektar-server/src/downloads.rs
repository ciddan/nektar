//! The slot of the model downloads: FLM's models (pulls.rs) and Hugging Face's (hf/pull.rs) are
//! downloaded one at a time, of whichever kind. The page follows a download as a stream of
//! snapshots and can stop it. A download belongs to the server, not the page: the page can leave
//! and come back to it.
//!
//! Each kind keeps its last download, for the page to show after it has ended. A removal of one
//! of FLM's models takes the slot too, so one of FLM's downloads and a removal never overlap.

use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use parking_lot::Mutex;
use serde_json::json;
use tokio::sync::watch;

use crate::hf::HfPull;
use crate::pulls::FlmPull;
use crate::{json::reply, random_hex};

/// A refusal from the Models routes: its status, and the message the page shows.
#[derive(Debug)]
pub struct ModelError {
    pub status: StatusCode,
    pub message: String,
}

impl ModelError {
    pub fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }
}

impl IntoResponse for ModelError {
    fn into_response(self) -> Response {
        reply(self.status, json!({"error": self.message}))
    }
}

/// What the page is sent of a download.
pub trait Snapshot: serde::Serialize + Clone + PartialEq + Send + Sync + 'static {
    /// whether the download is still going
    fn is_active(&self) -> bool;
}

/// A kind of download: what the slot keeps of one.
pub trait Pull: Sized + Send + 'static {
    type Snapshot: Snapshot;

    /// Whether one of this kind waits for a removal to finish.
    const WAITS_FOR_REMOVAL: bool;

    /// The last download of this kind.
    fn last(state: &mut State) -> &mut Option<Job<Self>>;

    /// What the page is sent of it now.
    fn snapshot(&self) -> &Self::Snapshot;

    /// Has it stop, as the page asked. The files so far stay, for the next try to continue.
    fn stop(&mut self) -> Result<(), ModelError>;

    /// Has it stop, as the server is going away.
    fn close(&mut self);
}

/// A download, going or ended.
pub struct Job<P: Pull> {
    id: String,
    pull: P,
    /// what the page's streams are sent: always the download as it is now
    snapshots: watch::Sender<P::Snapshot>,
}

impl<P: Pull> Job<P> {
    fn is_active(&self) -> bool {
        self.pull.snapshot().is_active()
    }

    /// Changes it, and tells the page's streams when that changed what they are sent.
    fn change<T>(&mut self, change: impl FnOnce(&mut P) -> T) -> T {
        let result = change(&mut self.pull);
        let now = self.pull.snapshot();
        self.snapshots.send_if_modified(|sent| {
            let changed = sent != now;
            if changed {
                sent.clone_from(now);
            }
            changed
        });
        result
    }
}

#[derive(Default)]
pub struct State {
    pub flm: Option<Job<FlmPull>>,
    pub hf: Option<Job<HfPull>>,
    removing: bool,
    closing: bool,
}

impl State {
    /// Refuses while a download of either kind runs, or a removal that kind `P` waits for.
    fn check_free<P: Pull>(&self) -> Result<(), ModelError> {
        if P::WAITS_FOR_REMOVAL && self.removing {
            return Err(conflict("Wait for the model removal to finish."));
        }
        let flm = self.flm.as_ref().is_some_and(Job::is_active);
        let hf = self.hf.as_ref().is_some_and(Job::is_active);
        if self.closing || flm || hf {
            return Err(conflict("A model download is already running."));
        }
        Ok(())
    }
}

/// The slot the downloads share.
#[derive(Default)]
pub struct Downloads {
    state: Arc<Mutex<State>>,
}

/// The slot a removal holds: none of FLM's downloads starts until it is dropped.
pub struct RemovalSlot {
    state: Arc<Mutex<State>>,
}

impl Drop for RemovalSlot {
    fn drop(&mut self) {
        self.state.lock().removing = false;
    }
}

impl Downloads {
    /// Refuses while a download of kind `P` couldn't start. Only [`Downloads::begin`] settles it:
    /// this look spares the work before it.
    pub fn check_free<P: Pull>(&self) -> Result<(), ModelError> {
        self.state.lock().check_free::<P>()
    }

    /// Takes the slot for the download `start` begins, given the id it is to have. No other
    /// starts between the look whether the slot is free and its being taken. Answers its first
    /// snapshot.
    pub fn begin<P: Pull>(
        &self,
        start: impl FnOnce(String) -> Result<P, ModelError>,
    ) -> Result<P::Snapshot, ModelError> {
        let mut state = self.state.lock();
        state.check_free::<P>()?;
        let id = random_hex(32);
        let pull = start(id.clone())?;
        let snapshot = pull.snapshot().clone();
        *P::last(&mut state) = Some(Job {
            id,
            pull,
            snapshots: watch::Sender::new(snapshot.clone()),
        });
        Ok(snapshot)
    }

    /// Takes the slot for a removal of one of FLM's models.
    pub fn removal_slot(&self) -> Result<RemovalSlot, ModelError> {
        let mut state = self.state.lock();
        let busy = state.flm.as_ref().is_some_and(Job::is_active);
        if state.closing || state.removing || busy {
            return Err(conflict("Wait for the current model operation to finish."));
        }
        state.removing = true;
        Ok(RemovalSlot {
            state: self.state.clone(),
        })
    }

    /// The last download of kind `P`.
    pub fn snapshot<P: Pull>(&self) -> Option<P::Snapshot> {
        let mut state = self.state.lock();
        P::last(&mut state)
            .as_ref()
            .map(|job| job.pull.snapshot().clone())
    }

    /// The snapshots of download `id`, from the current one on.
    pub fn subscribe<P: Pull>(&self, id: &str) -> Result<watch::Receiver<P::Snapshot>, ModelError> {
        let mut state = self.state.lock();
        Ok(find::<P>(&mut state, id)?.snapshots.subscribe())
    }

    /// Stops download `id`. The files so far stay, for the next try to continue from.
    pub fn stop<P: Pull>(&self, id: &str) -> Result<P::Snapshot, ModelError> {
        let mut state = self.state.lock();
        let job = find::<P>(&mut state, id)?;
        job.change(P::stop)?;
        Ok(job.pull.snapshot().clone())
    }

    /// Changes download `id` of kind `P`; none when it isn't the last one any more.
    pub fn update<P: Pull, T>(&self, id: &str, change: impl FnOnce(&mut P) -> T) -> Option<T> {
        let mut state = self.state.lock();
        Some(find::<P>(&mut state, id).ok()?.change(change))
    }

    /// What `read` makes of the last download of kind `P`.
    pub fn read<P: Pull, T>(&self, read: impl FnOnce(&P) -> T) -> Option<T> {
        let mut state = self.state.lock();
        P::last(&mut state).as_ref().map(|job| read(&job.pull))
    }

    /// Drops the last download of kind `P`, if it has ended and `is_gone` says so of it.
    pub fn forget<P: Pull>(&self, is_gone: impl FnOnce(&P) -> bool) {
        let mut state = self.state.lock();
        let last = P::last(&mut state);
        if last
            .as_ref()
            .is_some_and(|job| !job.is_active() && is_gone(&job.pull))
        {
            *last = None;
        }
    }

    /// Stops a download and takes no more: the server is going away.
    pub fn close(&self) {
        let mut state = self.state.lock();
        state.closing = true;
        close(&mut state.flm);
        close(&mut state.hf);
    }

    /// Waits up to `timeout` for a download to end.
    pub async fn wait_idle(&self, timeout: Duration) {
        let (flm, hf) = {
            let state = self.state.lock();
            (
                state.flm.as_ref().map(|job| job.snapshots.subscribe()),
                state.hf.as_ref().map(|job| job.snapshots.subscribe()),
            )
        };
        let ended = async {
            tokio::join!(ended(flm), ended(hf));
        };
        let _ = tokio::time::timeout(timeout, ended).await;
    }
}

fn conflict(why: &str) -> ModelError {
    ModelError::new(StatusCode::CONFLICT, why)
}

/// The last download of kind `P`, when that is download `id`.
fn find<'a, P: Pull>(state: &'a mut State, id: &str) -> Result<&'a mut Job<P>, ModelError> {
    P::last(state)
        .as_mut()
        .filter(|job| job.id == id)
        .ok_or_else(|| {
            ModelError::new(
                StatusCode::NOT_FOUND,
                "That download is no longer available.",
            )
        })
}

fn close<P: Pull>(last: &mut Option<Job<P>>) {
    if let Some(job) = last.as_mut().filter(|job| job.is_active()) {
        job.change(P::close);
    }
}

async fn ended<S: Snapshot>(snapshots: Option<watch::Receiver<S>>) {
    if let Some(mut snapshots) = snapshots {
        let _ = snapshots.wait_for(|snapshot| !snapshot.is_active()).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both kinds' slots, each with a download that goes, named after its kind.
    fn both() -> Downloads {
        let downloads = Downloads::default();
        {
            let mut state = downloads.state.lock();
            state.flm = Some(job(FlmPull::going("flm")));
            state.hf = Some(job(HfPull::going("hf")));
        }
        downloads
    }

    fn job<P: Pull>(pull: P) -> Job<P> {
        Job {
            id: "a".to_owned(),
            snapshots: watch::Sender::new(pull.snapshot().clone()),
            pull,
        }
    }

    fn phase<P: Pull>(downloads: &Downloads) -> String {
        let shown = json!(downloads.snapshot::<P>().unwrap());
        shown["phase"].as_str().unwrap().to_owned()
    }

    #[test]
    fn a_server_that_goes_away_stops_both_kinds_and_starts_neither() {
        let downloads = both();
        downloads.close();
        assert_eq!(phase::<FlmPull>(&downloads), "cancelling");
        assert!(downloads.read(HfPull::is_told_to_stop).unwrap());

        let empty = Downloads::default();
        empty.close();
        let refused = empty.begin(|_| Ok(FlmPull::going("m"))).err().unwrap();
        assert_eq!(refused.message, "A model download is already running.");
        assert!(empty.begin(|_| Ok(HfPull::going("m"))).is_err());
        assert!(empty.removal_slot().is_err());
    }

    #[test]
    fn a_stream_wakes_for_a_change_and_only_for_one() {
        let downloads = both();
        let mut sent = downloads.subscribe::<HfPull>("a").unwrap();
        downloads.update("a", |_: &mut HfPull| ());
        assert!(!sent.has_changed().unwrap());
        downloads.update("a", HfPull::end);
        assert!(sent.has_changed().unwrap());
        assert!(!sent.borrow_and_update().is_active());
    }

    #[test]
    fn a_download_is_forgotten_once_it_has_ended_and_its_model_is_gone() {
        let downloads = both();
        downloads.forget(|_: &HfPull| true);
        assert!(downloads.snapshot::<HfPull>().is_some(), "it still goes");
        downloads.update("a", HfPull::end);
        downloads.forget(|_: &HfPull| false);
        assert!(downloads.snapshot::<HfPull>().is_some(), "its model stays");
        downloads.forget(|_: &HfPull| true);
        assert!(downloads.snapshot::<HfPull>().is_none());
        assert!(downloads.snapshot::<FlmPull>().is_some(), "another kind's");
    }

    #[tokio::test]
    async fn the_end_is_waited_for_of_both_kinds() {
        let downloads = both();
        let mut waiting = std::pin::pin!(downloads.wait_idle(Duration::from_secs(60)));
        let mut still_waits = async || {
            tokio::select! {
                biased;
                () = &mut waiting => false,
                () = tokio::task::yield_now() => true,
            }
        };
        assert!(still_waits().await);
        downloads.update("a", HfPull::end);
        assert!(still_waits().await, "FLM's still goes");
        downloads.update("a", FlmPull::end);
        assert!(!still_waits().await);
    }
}
