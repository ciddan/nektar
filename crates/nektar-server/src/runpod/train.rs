//! What a pod is given to train, and how far it is: Nektar's queue (store/trainings.rs) handed to
//! AI Toolkit's a little at a time, by the watcher (watch.rs) at every look.
//!
//! Each step can be cut off anywhere and done again: a set sent twice is written over, and a
//! training made without Nektar hearing of it is found by its name, which no other has.

use std::sync::Arc;

use axum::http::StatusCode;

use super::client::{Answer, Failed};
use super::toolkit::{Job, Toolkit, is_running, refused};
use crate::App;
use crate::serve_settings::RunPodSettings;
use crate::store::{Error, Pod, STOPPED, Training, TrainingState};
use crate::training;

/// How many sets are sent in one look, which has more to do.
const SENT_AT_ONCE: usize = 2;
/// The most kept of what AI Toolkit says a training is doing.
const MAX_INFO: usize = 200;

/// What a look at a pod's trainings found.
#[derive(Default)]
pub struct Look {
    /// the pod has something in its queue
    pub busy: bool,
    /// the base model of the first training there
    pub model: Option<String>,
    /// all it was given has failed, and nothing else waits
    pub all_failed: bool,
    /// the one that runs, and its step
    pub running: Option<(String, u32)>,
    /// the steps left, of all that wait too
    pub steps_left: u32,
    /// what stands in the way
    pub trouble: Option<String>,
    /// all AI Toolkit has, as it said
    pub jobs: Vec<Job>,
}

pub struct Trainer<'a> {
    pub app: &'a Arc<App>,
    pub toolkit: &'a Toolkit,
    pub pod: &'a Pod,
    pub settings: &'a RunPodSettings,
    pub now: i64,
    /// since when this server has watched the pod: what came before says nothing of a standstill
    pub watched_since: i64,
    /// the pod is to end: it is given nothing more
    pub ending: bool,
}

impl Trainer<'_> {
    /// Sees how far the pod's trainings are, and gives it the next. None when AI Toolkit doesn't
    /// answer.
    pub async fn look(&self) -> Result<Result<Look, Failed>, Error> {
        let jobs = match self.toolkit.jobs().await {
            Ok(jobs) => jobs,
            Err(failed) => return Ok(Err(failed)),
        };
        let given = self.given().await?;
        // any of them moving on is a sign of life for the others, which wait for it
        let moved = given.iter().filter_map(|t| t.ended.or(t.changed));
        let moved = moved.fold(self.watched_since, i64::max);
        let one_runs = jobs.iter().any(|job| is_running(&job.status));
        let mut trouble = None;
        for training in given.iter().filter(|t| t.state.is_on_pod()) {
            let Some(id) = &training.job else { continue };
            if self.ending && !jobs.iter().any(|job| job.id == *id) {
                continue; // it is known by its files, or not at all
            }
            let done = match jobs.iter().find(|job| job.id == *id) {
                Some(job) => {
                    // one in the queue can't move while another runs
                    let still = is_running(&job.status) || !one_runs;
                    let still = still && self.now - moved >= self.stuck() && !self.ending;
                    self.follow(training, job, still).await?
                }
                None => {
                    let id = training.id.clone();
                    self.app
                        .store
                        .run(move |store| store.training_lost(&id))
                        .await?;
                    Ok(())
                }
            };
            trouble = done.err().map(|failed| failed.why).or(trouble);
        }
        if !self.ending {
            self.take_more().await?;
            let given = self.given().await?;
            let to_send = given.iter().filter(|t| t.state == TrainingState::Sending);
            for training in to_send.take(SENT_AT_ONCE) {
                if let Err(failed) = self.send(training, &jobs).await? {
                    trouble = Some(format!("{} isn't sent yet: {}", training.name, failed.why));
                }
            }
        }
        let mut look = self.sum_up(trouble).await?;
        look.jobs = jobs;
        Ok(Ok(look))
    }

    /// How long a training may go without a step, or a word of what it does, before it is given up.
    fn stuck(&self) -> i64 {
        i64::from(self.settings.limits.stuck_minutes) * 60_000
    }

    async fn given(&self) -> Result<Vec<Training>, Error> {
        let pod = self.pod.name.clone();
        self.app
            .store
            .run(move |store| store.trainings_on(&pod))
            .await
    }

    async fn sum_up(&self, trouble: Option<String>) -> Result<Look, Error> {
        let given = self.given().await?;
        let waiting = self
            .app
            .store
            .run(|store| store.trainings_waiting(u32::MAX))
            .await?;
        let on_pod: Vec<&Training> = given.iter().filter(|t| t.state.is_on_pod()).collect();
        let running = on_pod.iter().find(|t| t.state == TrainingState::Training);
        let left = on_pod.iter().map(|t| t.steps.saturating_sub(t.step));
        let left = left.chain(waiting.iter().map(|t| t.steps));
        Ok(Look {
            busy: on_pod.iter().any(|t| t.state != TrainingState::Sending),
            model: on_pod.first().and_then(|t| t.model.clone()),
            all_failed: !given.is_empty()
                && waiting.is_empty()
                && given.iter().all(|t| t.state == TrainingState::Failed),
            running: running.map(|t| (t.id.clone(), t.step)),
            steps_left: left.fold(0, u32::saturating_add),
            trouble,
            jobs: Vec::new(),
        })
    }

    /// Gives the pod trainings that wait, as many as Settings lets it have.
    async fn take_more(&self) -> Result<(), Error> {
        let (pod, at_once) = (self.pod.name.clone(), self.settings.at_once);
        self.app
            .store
            .run(move |store| {
                let given = store.trainings_on(&pod)?;
                let has = given.iter().filter(|t| t.state.is_on_pod()).count();
                let more = at_once.saturating_sub(u32::try_from(has).unwrap_or(u32::MAX));
                for training in store.trainings_waiting(more)? {
                    store.give_training(&training.id, &pod)?;
                }
                Ok(())
            })
            .await
    }

    /// Sends a training's set, and has it wait its turn there.
    async fn send(&self, training: &Training, jobs: &[Job]) -> Result<Answer<()>, Error> {
        if training.stop {
            let there = jobs.iter().find(|job| job.name == training.name);
            if let Some(job) = there
                && let Err(failed) = self.toolkit.delete(&job.id).await
            {
                return Ok(Err(failed));
            }
            self.end(training, TrainingState::Stopped, STOPPED, None)
                .await?;
            return Ok(Ok(()));
        }
        let sent = match self.hand_over(training, jobs).await? {
            Ok(job) => job,
            Err(failed) if refused(&failed) => {
                self.end(training, TrainingState::Failed, &failed.why, None)
                    .await?;
                return Ok(Ok(()));
            }
            Err(failed) => return Ok(Err(failed)),
        };
        let (id, now) = (training.id.clone(), self.now);
        self.app
            .store
            .run(move |store| store.training_queued(&id, &sent, now))
            .await?;
        Ok(Ok(()))
    }

    /// Has AI Toolkit take the training, and answers its id for it.
    async fn hand_over(&self, training: &Training, jobs: &[Job]) -> Result<Answer<String>, Error> {
        let there = jobs.iter().find(|job| job.name == training.name);
        let job = match there {
            Some(job) => job.clone(),
            None => match self.make(training).await? {
                Ok(job) => job,
                Err(failed) => return Ok(Err(failed)),
            },
        };
        // one started already isn't again: it would go back in the queue as it runs
        let started = job.status != "stopped" || job.step > 0;
        let start = async || {
            if !started {
                self.toolkit.start(&job.id).await?;
            }
            self.toolkit.start_queue().await
        };
        Ok(start().await.map(|()| job.id.clone()))
    }

    async fn make(&self, training: &Training) -> Result<Answer<Job>, Error> {
        let (id, app) = (training.id.clone(), self.app.clone());
        let read = tokio::task::spawn_blocking(move || {
            let config = app.store.training_config(&id)?;
            let set = training::kept_set(&app.config.data_dir, &id, &config);
            Ok::<_, Error>((config, set))
        });
        let (config, set) = read.await??;
        let set = match set {
            Ok(set) => set,
            // as good as refused: it won't be otherwise the next time
            Err(why) => {
                let status = Some(StatusCode::BAD_REQUEST);
                return Ok(Err(Failed { status, why }));
            }
        };
        let make = async || {
            let datasets = self.toolkit.set_up().await?;
            self.toolkit.upload(&training.name, set.files).await?;
            let config = training::for_pod(config, &training.name, &datasets);
            self.toolkit.make(&training.name, &config).await
        };
        Ok(make().await)
    }

    /// Writes down what the pod says of a training; stops one the user wants stopped, or that
    /// `still` hasn't moved after long.
    async fn follow(
        &self,
        training: &Training,
        job: &Job,
        still: bool,
    ) -> Result<Answer<()>, Error> {
        match job.status.as_str() {
            "completed" => {
                self.end_as(training, TrainingState::Done, None, None)
                    .await?;
                return Ok(Ok(()));
            }
            "error" => {
                let log = self.toolkit.log(&job.id).await.unwrap_or_default();
                let why = reason(training, &job.info, &log);
                self.end(training, TrainingState::Failed, &why, Some(log))
                    .await?;
                return Ok(Ok(()));
            }
            "stopped" => {
                let why = if training.stop {
                    STOPPED
                } else {
                    "It was stopped on the pod."
                };
                self.end(training, TrainingState::Stopped, why, None)
                    .await?;
                return Ok(Ok(()));
            }
            _ => {}
        }
        let runs = is_running(&job.status);
        let stuck = still
            && (!runs || (job.step, cut(&job.info)) == (training.step, training.info.clone()));
        if training.stop || stuck {
            let stopped = if runs {
                self.toolkit.stop(&job.id).await
            } else {
                self.toolkit.delete(&job.id).await
            };
            if stopped.is_ok() && stuck && !training.stop {
                let log = self.toolkit.log(&job.id).await.ok();
                let why = format!(
                    "Nothing came of it for {} minutes.",
                    self.settings.limits.stuck_minutes
                );
                self.end(training, TrainingState::Failed, &why, log).await?;
            } else if stopped.is_ok() && !runs {
                self.end(training, TrainingState::Stopped, STOPPED, None)
                    .await?;
            }
            return Ok(stopped);
        }
        if !runs && self.ending {
            return Ok(Ok(()));
        }
        if !runs {
            // it stops by itself between two trainings
            return Ok(self.toolkit.start_queue().await);
        }
        let (id, step, info, now) = (training.id.clone(), job.step, cut(&job.info), self.now);
        self.app
            .store
            .run(move |store| store.training_seen(&id, step, &info, now))
            .await?;
        Ok(Ok(()))
    }

    async fn end(
        &self,
        training: &Training,
        state: TrainingState,
        why: &str,
        log: Option<String>,
    ) -> Result<(), Error> {
        self.end_as(training, state, Some(why.to_owned()), log)
            .await
    }

    async fn end_as(
        &self,
        training: &Training,
        state: TrainingState,
        why: Option<String>,
        log: Option<String>,
    ) -> Result<(), Error> {
        let (id, now) = (training.id.clone(), self.now);
        self.app
            .store
            .run(move |store| store.end_training(&id, state, why.as_deref(), log.as_deref(), now))
            .await
    }
}

fn cut(info: &str) -> String {
    info.trim().chars().take(MAX_INFO).collect()
}

/// Why a training failed, for the user: what is known of the usual reasons, else AI Toolkit's
/// own word.
fn reason(training: &Training, info: &str, log: &str) -> String {
    let says = |words: &[&str]| words.iter().any(|w| info.contains(w) || log.contains(w));
    if says(&["GatedRepoError", "gated repo", "401 Client Error"]) {
        let model = training.model.as_deref().unwrap_or("the base model");
        return format!(
            "Hugging Face didn't let the pod have {model}. Accept the model's terms on Hugging \
             Face with the account the token is from, and check the token in RunPod's secret."
        );
    }
    if says(&["OutOfMemoryError", "CUDA out of memory"]) {
        return "The GPU ran out of memory.".to_owned();
    }
    match cut(info) {
        none if none.is_empty() => "AI Toolkit didn't say why.".to_owned(),
        info => info,
    }
}
