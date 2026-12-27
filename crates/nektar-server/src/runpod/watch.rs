//! The pods Nektar rents, from the user's approval until RunPod says they are gone.
//!
//! One task tends them, a step at a time ([`tend`]): it reads the store, asks RunPod, and writes
//! down what it found. Nothing it needs to go on is kept only in memory, so a server that stops
//! at any point goes on from there when it is back. What must not happen is a pod left running:
//!
//! - A pod is written down before it is asked for. An answer that is lost is looked for among
//!   the account's pods, by the pod's name, before another is asked for.
//! - Each pod has a time at which RunPod stops it by itself (its lease), moved on while Nektar is
//!   there to do it, and never past the time the approval's money is spent.
//! - A pod to end is terminated again and again until RunPod no longer has it.
//!
//! Nor may a pod be terminated with something on it that was trained and isn't here (fetch.rs): one
//! that is to end gives it first, and one that RunPod stopped is started again for it, once. What
//! can't be had like that stays on the stopped pod's disk until the user says what to do.
//!
//! What is trained on a pod is in train.rs. It is given its first training as soon as AI Toolkit
//! answers, and must have that one's base model downloaded within minutes ([`judge`]): RunPod's
//! machines are now and then very slow. One that isn't ready is given up and another rented under
//! the same approval, as many as Settings allows. How long each thing may take is set there too
//! ([`RunPodLimits`]), and read anew at each step.

mod ending;

use std::collections::VecDeque;
use std::sync::Arc;

use axum::http::StatusCode;
use parking_lot::Mutex;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use super::client::{Failed, Gpu, NewPod, RunPod, Stock};
use super::fetch::{Fetched, Fetcher, Fetching};
use super::tell::tell;
use super::toolkit::{Answers, Job, Toolkit, is_running};
use super::train::{Look, Trainer};
use crate::serve_settings::{RunPodLimits, RunPodSettings};
use crate::store::{Approved, Error, FileKind, Files, POD_PREFIX, Pod, PodState, Rental, Training};
use crate::{App, random_hex, serve_settings};

const MINUTE: i64 = 60_000;

/// A pod's lease is moved on once it can be by this much.
const LEASE_STEP: i64 = 15 * MINUTE;
/// How many looks in a row AI Toolkit must miss, over the time in Settings, to be given up: one after a
/// night's sleep isn't enough.
const MISSES: u32 = 20;
/// The steps a training's speed is measured over, at least.
const PACE_STEPS: u32 = 5;
/// A pod ends this long before its money is spent, to have the time to.
pub(super) const WRAP_UP: i64 = 5 * MINUTE;
/// How long after a start RunPod may still say the pod is stopped, and AI Toolkit find nothing.
const SETTLED_AFTER: i64 = 2 * MINUTE;
/// How long a pod whose create request had no answer is looked for.
const LOST_AFTER: i64 = 3 * MINUTE;
/// What the speed of a download is measured over, and the least that says anything.
const SPEED_OVER: i64 = MINUTE;
const SPEED_AFTER: i64 = 20_000;
/// How much dearer than approved a pod may be: what rounding makes.
const PRICE_SLACK: f64 = 0.005;

/// So many minutes, in ms.
fn minutes(n: u32) -> i64 {
    i64::from(n) * MINUTE
}

/// A base model a pod has to download, by its Hugging Face repository.
struct BaseModel {
    repo: &'static str,
    /// its one file, and that file's size
    file: &'static str,
    bytes: u64,
}

const BASE_MODELS: [BaseModel; 1] = [BaseModel {
    repo: "krea/Krea-2-Raw",
    file: "raw.safetensors",
    bytes: 26_300_000_000,
}];

fn base_model(repo: &str) -> Option<&'static BaseModel> {
    BASE_MODELS.iter().find(|model| model.repo == repo)
}

impl BaseModel {
    /// Writes how many bytes of the model Hugging Face's cache on a pod holds, then `whole` once
    /// the file is all there: its name appears only then. The room the bytes take is counted, as
    /// a file may be given its full length before it is filled.
    fn measure(&self) -> String {
        let folder = self.repo.replace('/', "--");
        format!(
            "c=\"${{HF_HOME:-/root/.cache/huggingface}}/hub/models--{folder}\"; \
             du -sB1 \"$c/blobs\" 2>/dev/null | cut -f1; \
             for f in \"$c\"/snapshots/*/{}; do test -e \"$f\" && echo whole; done; true",
            self.file
        )
    }
}

/// What the watcher shares with the routes: a nudge, and what it saw last. The rest is in the
/// store.
#[derive(Default)]
pub struct Pods {
    wake: Notify,
    seen: Mutex<Seen>,
}

#[derive(Default, Clone)]
pub struct Seen {
    /// the pod the rest is of
    pod: String,
    /// since when this server has watched it
    since: i64,
    /// the looks AI Toolkit has missed in a row, and since when
    missed: Option<(u32, i64)>,
    pub(super) pace: Pace,
    /// AI Toolkit answered there
    pub(super) toolkit: bool,
    pub download: Option<Download>,
    /// what is on its way here
    pub fetching: Option<Fetching>,
    /// the training asked to leave a checkpoint, at which step, and when
    saving: Option<(String, u32, i64)>,
    /// since when it couldn't be started again
    wont_start: Option<i64>,
    /// it is stopped with files on it that only the user can have fetched, or given up: why
    pub stuck: Option<String>,
    /// what stands in the way now
    pub trouble: Option<String>,
}

impl Pods {
    /// Has the watcher look now.
    pub fn nudge(&self) {
        self.wake.notify_one();
    }

    /// What was last seen of the pod `name`, and what stands in the way.
    pub fn seen(&self, name: Option<&str>) -> Seen {
        let seen = self.seen.lock().clone();
        if Some(seen.pod.as_str()) == name {
            return seen;
        }
        Seen {
            trouble: seen.trouble,
            ..Seen::default()
        }
    }

    fn trouble(&self, why: Option<String>) {
        let mut seen = self.seen.lock();
        if why.is_some() && why != seen.trouble {
            tracing::warn!("rented pods: {}", why.as_deref().unwrap_or_default());
        }
        seen.trouble = why;
    }

    pub(super) fn fetching(&self, what: Option<Fetching>) {
        self.seen.lock().fetching = what;
    }

    /// The user wants it tried again.
    pub fn try_again(&self) {
        let mut seen = self.seen.lock();
        (seen.stuck, seen.wont_start) = (None, None);
    }

    fn look_at(&self, pod: &str, now: i64) {
        let mut seen = self.seen.lock();
        if seen.pod != pod {
            *seen = Seen {
                pod: pod.to_owned(),
                since: now,
                trouble: seen.trouble.take(),
                ..Seen::default()
            };
        }
    }
}

/// How long a step takes, of the trainings on a pod: its samples and checkpoints counted in.
#[derive(Clone, Debug, Default)]
pub(super) struct Pace {
    /// the training measured now, and when it was at which step
    of: Option<(String, i64, u32)>,
    /// ms
    per_step: Option<f64>,
}

impl Pace {
    fn look(&mut self, running: Option<(String, u32)>, now: i64) {
        let Some((id, step)) = running else { return };
        match &self.of {
            Some((of, at, from)) if *of == id && step >= *from => {
                if step - from >= PACE_STEPS {
                    self.per_step = Some(as_f64(now - at) / f64::from(step - from));
                }
            }
            // the last one's pace is the best guess of this one's
            _ => self.of = Some((id, now, step)),
        }
    }

    /// How long `steps` take, in ms.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a float cast to an integer saturates, and a time past the end is far enough"
    )]
    pub(super) fn takes(&self, steps: u32) -> Option<i64> {
        self.per_step.map(|ms| (ms * f64::from(steps)) as i64)
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "milliseconds far below what a double counts exactly"
)]
fn as_f64(ms: i64) -> f64 {
    ms as f64
}

/// A base model on its way to a pod.
#[derive(Clone, Debug, Default)]
pub struct Download {
    pub total: u64,
    pub done: u64,
    whole: bool,
    /// the bytes there were at the times looked, over the last while
    looks: VecDeque<(i64, u64)>,
}

impl Download {
    fn look(&mut self, now: i64, done: u64, whole: bool) {
        self.done = if whole { self.total } else { done };
        self.whole = whole;
        self.looks.push_back((now, done));
        // one from before the time measured over stays, to measure all of it
        while self
            .looks
            .get(1)
            .is_some_and(|(at, _)| now - at >= SPEED_OVER)
        {
            self.looks.pop_front();
        }
    }

    /// Bytes a second, over the last while; none before there is enough to say.
    #[expect(
        clippy::cast_precision_loss,
        reason = "a speed, of far fewer bytes than a double counts exactly"
    )]
    pub fn speed(&self) -> Option<f64> {
        let ((from, before), (to, now)) = (self.looks.front()?, self.looks.back()?);
        let took = to - from;
        (took >= SPEED_AFTER).then(|| now.saturating_sub(*before) as f64 / (took as f64 / 1000.0))
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    Wait,
    Ready,
    /// it won't be ready in time
    Slow,
}

/// What to make of a pod asked for `elapsed` ms ago, where AI Toolkit is up and `download` is the
/// base model it needs. When it is judged it stays only when it has it, or will in time at the
/// speed it downloads; when its time is up it goes.
#[expect(
    clippy::cast_precision_loss,
    reason = "bytes and milliseconds far below what a double counts exactly"
)]
fn judge(elapsed: i64, download: Option<&Download>, limits: &RunPodLimits) -> Verdict {
    let Some(download) = download.filter(|d| !d.whole) else {
        return Verdict::Ready;
    };
    let ready_within = minutes(limits.ready_minutes);
    if elapsed >= ready_within {
        return Verdict::Slow;
    }
    if elapsed < minutes(limits.judged_minutes) {
        return Verdict::Wait;
    }
    // not measured yet, as when Nektar has just started: a little longer
    let Some(speed) = download.speed() else {
        return Verdict::Wait;
    };
    let left = download.total.saturating_sub(download.done) as f64;
    let ready_at = elapsed as f64 + left / speed.max(1.0) * 1000.0;
    if ready_at <= ready_within as f64 {
        Verdict::Wait
    } else {
        Verdict::Slow
    }
}

/// Tends the pods until the task is ended, with the server. With none, it asks RunPod nothing.
pub fn watch(app: &Arc<App>) -> JoinHandle<()> {
    if let Err(error) =
        crate::training::clear_folders(&app.store, &app.config.data_dir, app.clock.now_ms())
    {
        tracing::warn!("old trainings' folders: {error}");
    }
    let app = app.clone();
    tokio::spawn(async move {
        loop {
            let more = match tend(&app).await {
                Ok(more) => more,
                Err(error) => {
                    app.pods
                        .trouble(Some(format!("The data store failed: {error}")));
                    true
                }
            };
            if let Err(error) = tell(&app).await {
                tracing::warn!("the notes of trainings: {error}");
            }
            if more {
                tokio::select! {
                    () = tokio::time::sleep(app.config.runpod_every) => {}
                    () = app.pods.wake.notified() => {}
                }
            } else {
                app.pods.trouble(None);
                app.pods.wake.notified().await;
            }
        }
    })
}

/// RunPod as the settings have it now.
pub fn runpod(app: &App) -> Result<RunPod, String> {
    let file = app.config.config_file.as_deref();
    let key = file
        .and_then(serve_settings::read_runpod_key)
        .ok_or_else(|| "There is no RunPod API key in Settings.".to_owned())?;
    RunPod::new(&app.config.runpod_url, key)
}

/// One step. False when there is nothing left to tend.
async fn tend(app: &Arc<App>) -> Result<bool, Error> {
    let (live, rental) = app
        .store
        .run(|store| Ok((store.live_pods()?, store.latest_rental()?)))
        .await?;
    let open = rental.as_ref().is_some_and(|r| r.closed.is_none());
    if live.is_empty() && !open {
        return Ok(false);
    }
    let step = Step {
        app,
        runpod: match runpod(app) {
            Ok(runpod) => runpod,
            Err(why) => {
                app.pods.trouble(Some(why));
                return Ok(true);
            }
        },
        settings: super::settings(&app.config),
        now: app.clock.now_ms(),
    };
    let done = match (live.into_iter().next(), rental) {
        (Some(pod), rental) => {
            app.pods.look_at(&pod.name, step.now);
            step.pod(pod, rental).await?
        }
        (None, Some(rental)) => step.rent(rental).await?,
        (None, None) => Ok(()),
    };
    app.pods.trouble(done.err());
    Ok(true)
}

const ALL_FAILED: &str = "Every training on it failed.";

/// What a step came to: done, or what stands in the way until the next.
type Done = Result<Result<(), String>, Error>;

struct Step<'a> {
    app: &'a Arc<App>,
    runpod: RunPod,
    settings: RunPodSettings,
    now: i64,
}

impl Step<'_> {
    async fn pod(&self, pod: Pod, rental: Option<Rental>) -> Done {
        let Some(id) = pod.runpod_id.clone() else {
            return self.find(pod).await;
        };
        let status = match self.runpod.pod(&id).await {
            Ok(found) if found.is_gone() => Ok(None),
            Ok(found) => Ok(Some(found.status)),
            Err(failed) if failed.is(StatusCode::NOT_FOUND) => Ok(None),
            Err(failed) => Err(failed.why),
        };
        if let Ok(Some(status)) = &status
            && self.is_written_down(&pod, status).await?
        {
            return Ok(Ok(()));
        }
        let rental = rental.filter(|rental| rental.pods.iter().any(|p| p.name == pod.name));
        let open = pod.state != PodState::Ending;
        // a pod whose approval is over has no business running
        let rental = match rental {
            Some(rental) if open && rental.closed.is_none() => rental,
            rental => return self.wind_up(&pod, &id, status, rental).await,
        };
        if self.now >= rental.cap_reached(pod.price, self.now) - WRAP_UP {
            let why = format!("It reached its cap of ${}.", rental.approved.cap_usd);
            return self.end(&rental, why).await;
        }
        let approved = rental.approved.gpus.iter().find(|gpu| gpu.id == pod.gpu);
        if approved.is_none_or(|gpu| pod.price > gpu.price + PRICE_SLACK) {
            let why = format!(
                "RunPod asked ${:.2} an hour, more than approved.",
                pod.price
            );
            return self.end(&rental, why).await;
        }
        let status = match status {
            Ok(status) => status,
            Err(why) => return Ok(Err(why)),
        };
        match (status.as_deref(), pod.state) {
            (None, _) => match self.is_gone(&id).await {
                Ok(true) => {
                    self.end(&rental, "RunPod ended the pod.".to_owned())
                        .await?
                        .ok();
                    self.gone(&pod).await
                }
                Ok(false) => Ok(Err("RunPod doesn't find the pod it lists.".to_owned())),
                Err(why) => Ok(Err(why)),
            },
            (Some("EXITED"), _) => {
                self.end(&rental, "RunPod stopped the pod.".to_owned())
                    .await
            }
            (Some("ERROR"), PodState::Ready) => {
                self.end(&rental, "The pod failed.".to_owned()).await
            }
            (Some("ERROR"), _) => self.give_up(&pod, "It failed to start.").await,
            (Some(_), PodState::Ready) => self.ready(&pod, &id, &rental).await,
            (Some(_), _) => self.starting(&pod, &id, &rental).await,
        }
    }

    /// A pod RunPod never answered for: it is there under its name, or was never made.
    async fn find(&self, pod: Pod) -> Done {
        let pods = match self.runpod.pods().await {
            Ok(pods) => pods,
            Err(failed) => return Ok(Err(failed.why)),
        };
        if let Some(found) = pods.iter().find(|p| p.name == pod.name && !p.is_gone()) {
            let (id, center) = (found.id.clone(), found.data_center_id.clone());
            let price = found.cost.unwrap_or(pod.price);
            self.app
                .store
                .run(move |store| store.pod_placed(&pod.name, &id, price, center.as_deref()))
                .await?;
            self.app.pods.nudge();
            return Ok(Ok(()));
        }
        if self.now - pod.created < LOST_AFTER {
            return Ok(Err("RunPod hasn't said whether it made the pod.".to_owned()));
        }
        self.gone(&pod).await
    }

    /// Writes down that RunPod has stopped a pod, or that it runs again: what it costs hangs on it.
    /// Whether there was something to write.
    async fn is_written_down(&self, pod: &Pod, status: &str) -> Result<bool, Error> {
        let (name, now) = (pod.name.clone(), self.now);
        let just_started = pod.restarted.is_some_and(|at| now - at < SETTLED_AFTER);
        match (status, pod.stopped) {
            ("EXITED", None) if !just_started => {
                // RunPod did it at the time it was given, unless something else did before
                let at = now.min(pod.stop_at);
                let store = &self.app.store;
                store.run(move |store| store.pod_stopped(&name, at)).await?;
            }
            ("RUNNING", Some(_)) => {
                let store = &self.app.store;
                store
                    .run(move |store| store.pod_restarted(&name, now, None))
                    .await?;
            }
            _ => return Ok(false),
        }
        self.app.pods.nudge();
        Ok(true)
    }

    async fn fetch(
        &self,
        pod: &Pod,
        toolkit: &Toolkit,
        jobs: &[Job],
        ending: bool,
    ) -> Result<Fetched, Error> {
        let fetcher = Fetcher {
            app: self.app,
            toolkit,
            pod,
            now: self.now,
            ending,
        };
        let fetched = fetcher.fetch(jobs).await?;
        if fetched.go_on {
            self.app.pods.nudge();
        }
        Ok(fetched)
    }

    /// Terminates a pod, and believes it gone only when RunPod neither finds nor lists it.
    async fn terminate(&self, pod: &Pod, id: &str) -> Done {
        let asked = self.runpod.terminate(id).await;
        match self.is_gone(id).await {
            Ok(true) => self.gone(pod).await,
            Ok(false) => Ok(Err(match asked {
                Ok(()) => format!("Waiting for RunPod to end {}.", pod.name),
                Err(failed) => format!("{} isn't ended yet: {}", pod.name, failed.why),
            })),
            Err(why) => Ok(Err(why)),
        }
    }

    async fn is_gone(&self, id: &str) -> Result<bool, String> {
        match self.runpod.pod(id).await {
            Ok(pod) if !pod.is_gone() => return Ok(false),
            Err(failed) if !failed.is(StatusCode::NOT_FOUND) => return Err(failed.why),
            _ => {}
        }
        let listed = self.runpod.pods().await.map_err(|failed| failed.why)?;
        Ok(!listed.iter().any(|pod| pod.id == id && !pod.is_gone()))
    }

    async fn gone(&self, pod: &Pod) -> Done {
        let (name, now) = (pod.name.clone(), self.now);
        self.app
            .store
            .run(move |store| store.pod_gone(&name, now))
            .await?;
        self.app.pods.nudge();
        Ok(Ok(()))
    }

    /// Closes the approval, and has its pod end.
    async fn end(&self, rental: &Rental, why: String) -> Done {
        let (id, now) = (rental.id.clone(), self.now);
        self.app
            .store
            .run(move |store| store.end_rental(&id, &why, now))
            .await?;
        self.app.pods.nudge();
        Ok(Ok(()))
    }

    async fn give_up(&self, pod: &Pod, why: &'static str) -> Done {
        let name = pod.name.clone();
        self.app
            .store
            .run(move |store| store.give_up_pod(&name, why))
            .await?;
        self.app.pods.nudge();
        Ok(Ok(()))
    }

    /// Sees how far the pod's trainings are, and gives it the next.
    async fn look(&self, pod: &Pod, toolkit: &Toolkit) -> Result<Result<Look, Failed>, Error> {
        let trainer = Trainer {
            app: self.app,
            toolkit,
            pod,
            settings: &self.settings,
            now: self.now,
            watched_since: self.app.pods.seen(Some(&pod.name)).since,
            ending: pod.state == PodState::Ending,
        };
        let look = trainer.look().await?;
        let mut seen = self.app.pods.seen.lock();
        match &look {
            Ok(look) => {
                seen.missed = None;
                seen.pace.look(look.running.clone(), self.now);
            }
            Err(_) => {
                let (misses, since) = seen.missed.unwrap_or((0, self.now));
                seen.missed = Some((misses + 1, since));
            }
        }
        Ok(look)
    }

    fn toolkit(&self, pod: &Pod, id: &str) -> Result<Toolkit, String> {
        let address = super::toolkit_address(&self.app.config, id);
        Toolkit::new(address, pod.password.clone())
    }

    async fn starting(&self, pod: &Pod, id: &str, rental: &Rental) -> Done {
        let elapsed = self.now - pod.created;
        let limits = &self.settings.limits;
        let toolkit = match self.toolkit(pod, id) {
            Ok(toolkit) => toolkit,
            Err(why) => return Ok(Err(why)),
        };
        if !self.app.pods.seen(Some(&pod.name)).toolkit {
            match toolkit.answers().await {
                Answers::NotYet if elapsed >= minutes(limits.judged_minutes) => {
                    return self.give_up(pod, "AI Toolkit wasn't up in time.").await;
                }
                Answers::NotYet => return Ok(Ok(())),
                Answers::Yes => self.app.pods.seen.lock().toolkit = true,
                Answers::Anyone => {
                    let why = "AI Toolkit let Nektar in without the password, as it would anyone. \
                               Its image is too old, or the template overrides it.";
                    return self.end(rental, why.to_owned()).await;
                }
            }
        }
        let look = match self.look(pod, &toolkit).await? {
            Ok(look) => look,
            Err(_) if elapsed >= minutes(limits.ready_minutes) => {
                return self.give_up(pod, "AI Toolkit stopped answering.").await;
            }
            Err(failed) => return Ok(Err(failed.why)),
        };
        if look.all_failed {
            return self.end(rental, ALL_FAILED.to_owned()).await;
        }
        let download = match look.model.as_deref().and_then(base_model) {
            Some(model) => Some(self.measure(id, model).await),
            None => None,
        };
        match judge(elapsed, download.as_ref(), limits) {
            Verdict::Wait => {}
            Verdict::Slow => {
                let why = "The base model downloaded too slowly.";
                return self.give_up(pod, why).await;
            }
            Verdict::Ready => {
                let name = pod.name.clone();
                self.app
                    .store
                    .run(move |store| store.pod_ready(&name))
                    .await?;
            }
        }
        Ok(look.trouble.map_or(Ok(()), Err))
    }

    /// Sees how much of a base model the pod has.
    async fn measure(&self, id: &str, model: &BaseModel) -> Download {
        let written = self.runpod.run(id, &model.measure()).await;
        let mut seen = self.app.pods.seen.lock();
        let download = seen.download.get_or_insert_with(|| Download {
            total: model.bytes,
            ..Download::default()
        });
        if let Some(written) = written {
            let done = written.lines().next().and_then(|n| n.trim().parse().ok());
            let whole = written.lines().any(|line| line.trim() == "whole");
            download.look(self.now, done.unwrap_or_default(), whole);
        }
        download.clone()
    }

    async fn ready(&self, pod: &Pod, id: &str, rental: &Rental) -> Done {
        let toolkit = match self.toolkit(pod, id) {
            Ok(toolkit) => toolkit,
            Err(why) => return Ok(Err(why)),
        };
        let (look, trouble) = match self.look(pod, &toolkit).await? {
            Ok(mut look) => {
                let fetched = self.fetch(pod, &toolkit, &look.jobs, false).await?;
                let trouble = look.trouble.take().or(fetched.trouble);
                (Some(look), trouble)
            }
            Err(failed) => (None, Some(failed.why)),
        };
        let seen = self.app.pods.seen(Some(&pod.name));
        let limits = &self.settings.limits;
        let stuck = minutes(limits.stuck_minutes);
        let given_up = |(misses, since)| misses >= MISSES && self.now - since >= stuck;
        if seen.missed.is_some_and(given_up) {
            let why = "AI Toolkit stopped answering.";
            return self.end(rental, why.to_owned()).await;
        }
        if look.as_ref().is_some_and(|look| look.all_failed) {
            return self.end(rental, ALL_FAILED.to_owned()).await;
        }
        // as it was, while it doesn't answer
        let idle_since = match &look {
            Some(look) if look.busy => None,
            Some(_) => pod.idle_since.or(Some(self.now)),
            None => pod.idle_since,
        };
        let idle = minutes(rental.approved.idle_minutes);
        if idle_since.is_some_and(|since| self.now - since >= idle) {
            let why = "It had nothing to train.";
            return self.end(rental, why.to_owned()).await;
        }
        if idle_since != pod.idle_since {
            let name = pod.name.clone();
            self.app
                .store
                .run(move |store| store.pod_idle(&name, idle_since))
                .await?;
        }
        let takes = look.and_then(|look| seen.pace.takes(look.steps_left));
        let ahead = takes.map_or(minutes(limits.off_unknown_minutes), |takes| {
            takes.saturating_add(minutes(limits.off_minutes))
        });
        if let Err(why) = self.lease(pod, id, rental, ahead).await? {
            return Ok(Err(why));
        }
        Ok(trouble.map_or(Ok(()), Err))
    }

    /// Has RunPod stop the pod by itself `ahead` ms from now, but not past the cap.
    async fn lease(&self, pod: &Pod, id: &str, rental: &Rental, ahead: i64) -> Done {
        let cap = rental.cap_reached(pod.price, self.now);
        let stop_at = self.now.saturating_add(ahead).min(cap);
        if stop_at < pod.stop_at + LEASE_STEP {
            return Ok(Ok(()));
        }
        if let Err(failed) = self.runpod.lease(id, stop_at).await {
            return Ok(Err(failed.why));
        }
        let name = pod.name.clone();
        self.app
            .store
            .run(move |store| store.pod_leased(&name, stop_at))
            .await?;
        Ok(Ok(()))
    }

    /// Rents a pod for an approval that has none: its first, or the one after a slow one.
    async fn rent(&self, rental: Rental) -> Done {
        let limits = &self.settings.limits;
        if rental.pods.len() >= limits.pods_tried as usize {
            let why = match rental.pods.len() {
                1 => "The one pod tried didn't get ready.".to_owned(),
                tried => format!("{tried} pods were tried, and none got ready."),
            };
            return self.end(&rental, why).await;
        }
        let since = rental
            .pods
            .iter()
            .filter_map(|pod| pod.ended)
            .fold(rental.created, i64::max);
        let stop = match self.runpod.gpus().await {
            Err(failed) => Stop::ForNow(failed.why),
            Ok(gpus) => match self.rent_one_of(&rental, &gpus).await? {
                None => return Ok(Ok(())),
                Some(stop) => stop,
            },
        };
        match stop {
            Stop::ForGood(why) => self.end(&rental, why).await,
            // an approval isn't for a pod that comes hours later
            Stop::ForNow(why) if self.now - since >= minutes(limits.gpu_wait_minutes) => {
                self.end(&rental, format!("No pod could be rented. {why}"))
                    .await
            }
            Stop::ForNow(why) => Ok(Err(why)),
        }
    }

    /// Asks for the approved GPUs in turn. None when a pod was asked for, whether or not its
    /// answer came.
    async fn rent_one_of(&self, rental: &Rental, gpus: &[Gpu]) -> Result<Option<Stop>, Error> {
        let mut dearer = 0;
        let mut last = None;
        for approved in &rental.approved.gpus {
            let gpu = match offer(approved, gpus) {
                Ok(gpu) => gpu,
                Err(Unfit::Dearer) => {
                    dearer += 1;
                    continue;
                }
                Err(Unfit::NotFree) => continue,
            };
            let cap = rental.cap_reached(gpu.price, self.now);
            let ready_within = minutes(self.settings.limits.ready_minutes);
            if cap - self.now <= ready_within + WRAP_UP {
                let why = "What is left of the cap doesn't pay for another pod.";
                return Ok(Some(Stop::ForGood(why.to_owned())));
            }
            let Some(failed) = self.ask_for(rental, gpu, cap).await? else {
                return Ok(None);
            };
            if let Some(stop) = no_use_going_on(&failed) {
                return Ok(Some(stop));
            }
            last = Some(failed.why);
        }
        Ok(Some(match last {
            Some(why) => Stop::ForNow(why),
            None if dearer == rental.approved.gpus.len() => {
                Stop::ForGood("RunPod's price has gone up since you approved it.".to_owned())
            }
            None => Stop::ForNow("None of the GPUs approved is free now.".to_owned()),
        }))
    }

    /// Writes a pod with this GPU down and asks RunPod for it. The refusal, if it was refused.
    async fn ask_for(&self, rental: &Rental, gpu: &Gpu, cap: i64) -> Result<Option<Failed>, Error> {
        let pod = Pod {
            name: format!("{POD_PREFIX}{}", random_hex(12)),
            runpod_id: None,
            password: random_hex(48),
            state: PodState::Creating,
            gpu: gpu.id.clone(),
            price: gpu.price,
            data_center: None,
            created: self.now,
            idle_since: None,
            stop_at: (self.now + minutes(self.settings.limits.off_unknown_minutes)).min(cap),
            ended: None,
            slow: false,
            why: None,
            stopped: None,
            stopped_ms: 0,
            restarted: None,
            starts: 0,
            leave_files: false,
        };
        let (id, row) = (rental.id.clone(), pod.clone());
        let store = &self.app.store;
        if !store.run(move |store| store.add_pod(&id, &row)).await? {
            return Ok(None); // the user ended it meanwhile
        }
        let new = NewPod {
            name: &pod.name,
            template: &rental.approved.template,
            gpu: &pod.gpu,
            disk_gb: rental.approved.disk_gb,
            data_centers: &elsewhere(rental, gpu),
            stop_at: pod.stop_at,
            password: &pod.password,
        };
        let made = self.runpod.create(&new).await;
        match made {
            Ok(made) => {
                let price = made.cost.unwrap_or(pod.price);
                store
                    .run(move |store| {
                        let center = made.data_center_id.as_deref();
                        store.pod_placed(&pod.name, &made.id, price, center)
                    })
                    .await?;
            }
            Err(failed) if failed.refused() => {
                store.run(move |store| store.drop_pod(&pod.name)).await?;
                return Ok(Some(failed));
            }
            // no answer: it is looked for by its name
            Err(_) => self.app.pods.nudge(),
        }
        Ok(None)
    }
}

/// The data centers that have the GPU and where no pod of this rental was slow. None, which
/// leaves the choice to RunPod, before one was, or when there is nowhere else.
fn elsewhere(rental: &Rental, gpu: &Gpu) -> Vec<String> {
    let slow: Vec<&str> = rental
        .pods
        .iter()
        .filter(|pod| pod.slow)
        .filter_map(|pod| pod.data_center.as_deref())
        .collect();
    if slow.is_empty() {
        return Vec::new();
    }
    let centers = gpu.data_centers.iter();
    centers
        .filter(|center| !slow.contains(&center.as_str()))
        .cloned()
        .collect()
}

/// Why no pod was asked for.
enum Stop {
    /// worth trying again in a while
    ForNow(String),
    ForGood(String),
}

/// Whether a refusal to make a pod would be the same for every other GPU: none when the next is
/// worth asking for. RunPod says 400 both for a GPU it has none of and for some mistakes.
fn no_use_going_on(failed: &Failed) -> Option<Stop> {
    match failed.status {
        Some(StatusCode::BAD_REQUEST | StatusCode::FORBIDDEN) => None,
        Some(StatusCode::TOO_MANY_REQUESTS) => Some(Stop::ForNow(failed.why.clone())),
        _ => Some(Stop::ForGood(failed.why.clone())),
    }
}

enum Unfit {
    NotFree,
    Dearer,
}

/// An approved GPU as RunPod offers it now, if there is one at no more than the price approved.
fn offer<'a>(approved: &Approved, gpus: &'a [Gpu]) -> Result<&'a Gpu, Unfit> {
    let gpu = gpus
        .iter()
        .find(|gpu| gpu.id == approved.id)
        .ok_or(Unfit::NotFree)?;
    if gpu.price > approved.price + PRICE_SLACK {
        Err(Unfit::Dearer)
    } else if gpu.stock == Stock::None {
        Err(Unfit::NotFree)
    } else {
        Ok(gpu)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1_000_000_000;

    /// A download of 26 GB, looked at every ten seconds until `now`, at `speed` MB/s.
    fn download(now: i64, speed: u64) -> Download {
        let mut download = Download {
            total: 26 * GB,
            ..Download::default()
        };
        for at in (30_000..=now).step_by(10_000) {
            let done = speed * 1000 * u64::try_from(at - 30_000).unwrap();
            download.look(at, done, done >= 26 * GB);
        }
        download
    }

    #[test]
    fn a_pod_is_judged_at_five_minutes_and_gets_ten_at_most() {
        use Verdict::{Ready, Slow, Wait};
        let at = |minutes: i64, speed| {
            let now = minutes * MINUTE;
            judge(now, Some(&download(now, speed)), &RunPodLimits::default())
        };
        // 26 GB at 200 MB/s take 130 s
        assert_eq!(at(2, 200), Wait);
        assert_eq!(at(3, 200), Ready);
        // at 50 MB/s, a little under nine minutes: kept, and ready in time
        assert_eq!(at(5, 50), Wait);
        assert_eq!(at(9, 50), Wait);
        assert_eq!(at(10, 50), Ready);
        // at 40, eleven
        assert_eq!(at(4, 40), Wait);
        assert_eq!(at(5, 40), Slow);
        // and one that stands still
        assert_eq!(at(5, 0), Slow);
        // unless Settings gives it longer
        let limits = RunPodLimits {
            ready_minutes: 12,
            ..RunPodLimits::default()
        };
        let slow = download(5 * MINUTE, 40);
        assert_eq!(judge(5 * MINUTE, Some(&slow), &limits), Wait);
    }

    #[test]
    fn the_pace_of_one_training_is_the_first_guess_of_the_next() {
        let mut pace = Pace::default();
        let at = |id: &str, step| Some((id.to_owned(), step));
        pace.look(at("a", 10), 0);
        pace.look(at("a", 12), 4000);
        assert_eq!(pace.takes(100), None, "too few steps to say");
        pace.look(at("a", 20), 20_000);
        assert_eq!(pace.takes(100), Some(200_000));
        pace.look(None, 30_000);
        pace.look(at("b", 0), 90_000);
        assert_eq!(pace.takes(100), Some(200_000));
        pace.look(at("b", 10), 100_000);
        assert_eq!(pace.takes(100), Some(100_000));
    }

    #[test]
    fn a_speed_not_measured_yet_gets_a_little_longer_but_not_past_ten_minutes() {
        let mut fresh = Download {
            total: 26 * GB,
            ..Download::default()
        };
        fresh.look(6 * MINUTE, 20 * GB, false);
        let judge = |minutes: i64, download: &Download| {
            super::judge(minutes * MINUTE, Some(download), &RunPodLimits::default())
        };
        assert_eq!(judge(6, &fresh), Verdict::Wait);
        assert_eq!(judge(10, &fresh), Verdict::Slow);
        // and one that finished while Nektar was off is ready, however late that is seen
        fresh.look(60 * MINUTE, 26 * GB, true);
        assert_eq!(judge(60, &fresh), Verdict::Ready);
    }

    #[test]
    fn the_speed_is_that_of_the_last_minute() {
        let mut download = download(3 * MINUTE, 100);
        assert_eq!(download.speed(), Some(100e6));
        let stuck_at = download.done;
        for at in 1..=7 {
            download.look(3 * MINUTE + at * 10_000, stuck_at, false);
        }
        assert_eq!(download.speed(), Some(0.0));
    }

    #[test]
    fn a_download_is_measured_by_the_room_it_takes_and_whole_once_it_has_its_name() {
        let cache = tempfile::tempdir().unwrap();
        let model = base_model("krea/Krea-2-Raw").unwrap();
        let measured = || {
            let ran = std::process::Command::new("sh")
                .args(["-c", &model.measure()])
                .env("HF_HOME", cache.path())
                .output()
                .unwrap();
            assert!(ran.status.success());
            String::from_utf8(ran.stdout).unwrap()
        };
        assert_eq!(measured(), "", "nothing there yet");
        let repo = cache.path().join("hub/models--krea--Krea-2-Raw");
        let (blobs, snapshot) = (repo.join("blobs"), repo.join("snapshots/abc"));
        std::fs::create_dir_all(&blobs).unwrap();
        std::fs::create_dir_all(&snapshot).unwrap();
        let blob = blobs.join("1.incomplete");
        std::fs::write(&blob, vec![7; 300_000]).unwrap();
        // given its full length at once, as some downloads are
        let file = std::fs::File::options().write(true).open(&blob).unwrap();
        file.set_len(model.bytes).unwrap();
        let bytes: u64 = measured().trim().parse().unwrap();
        assert!((300_000..1_000_000).contains(&bytes), "{bytes}");
        std::os::unix::fs::symlink(&blob, snapshot.join(model.file)).unwrap();
        assert!(measured().ends_with("whole\n"));
    }

    #[test]
    fn a_gpu_is_taken_only_free_and_at_the_price_approved() {
        let gpu = |price, stock| Gpu {
            id: "a".to_owned(),
            name: "A".to_owned(),
            memory_gb: 96,
            price,
            stock,
            data_centers: Vec::new(),
        };
        let approved = Approved {
            id: "a".to_owned(),
            price: 2.69,
        };
        let taken = |gpu| offer(&approved, &[gpu]).is_ok();
        assert!(taken(gpu(2.69, Stock::Low)));
        assert!(taken(gpu(2.5, Stock::Unknown)));
        assert!(!taken(gpu(2.7, Stock::High)));
        assert!(!taken(gpu(2.69, Stock::None)));
        assert!(offer(&approved, &[]).is_err());
    }
}
