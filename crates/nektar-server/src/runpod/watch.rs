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
//! A new pod must have AI Toolkit up, and the base model downloaded where there is one to train
//! on, within minutes ([`judge`]): RunPod's machines are now and then very slow. One that isn't
//! ready is given up and another rented under the same approval, [`MOST_PODS`] at most.

use std::collections::VecDeque;
use std::sync::Arc;

use axum::http::StatusCode;
use parking_lot::Mutex;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use super::client::{Failed, Gpu, NewPod, RunPod, Stock, Toolkit};
use crate::store::{Approved, Error, POD_PREFIX, Pod, PodState, Rental};
use crate::{App, random_hex, serve_settings};

const MINUTE: i64 = 60_000;

/// When a new pod is judged, from the request for it: ready by then, or as good as.
const JUDGED_AFTER: i64 = 5 * MINUTE;
/// The longest it gets.
const READY_WITHIN: i64 = 10 * MINUTE;
/// The pods asked for under one approval, at most, but for those RunPod refused.
pub const MOST_PODS: usize = 3;
/// How far ahead a pod's lease goes, and how little may be left of it before it is moved on.
const LEASE: i64 = 180 * MINUTE;
const LEASE_LEFT: i64 = 120 * MINUTE;
/// A pod ends this long before its money is spent, to have the time to.
const WRAP_UP: i64 = 5 * MINUTE;
/// How long a pod whose create request had no answer is looked for.
const LOST_AFTER: i64 = 3 * MINUTE;
/// How long an approval waits for a GPU to be free.
const GPU_WITHIN: i64 = 10 * MINUTE;
/// What the speed of a download is measured over, and the least that says anything.
const SPEED_OVER: i64 = MINUTE;
const SPEED_AFTER: i64 = 20_000;
/// How much dearer than approved a pod may be: what rounding makes.
const PRICE_SLACK: f64 = 0.005;

/// A base model a pod has to download, by its Hugging Face repository.
pub struct BaseModel {
    pub repo: &'static str,
    /// its one file, and that file's size
    file: &'static str,
    bytes: u64,
}

const BASE_MODELS: [BaseModel; 1] = [BaseModel {
    repo: "krea/Krea-2-Raw",
    file: "raw.safetensors",
    bytes: 26_300_000_000,
}];

pub fn base_model(repo: &str) -> Option<&'static BaseModel> {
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
    /// AI Toolkit answered there
    toolkit: bool,
    pub download: Option<Download>,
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

    fn look_at(&self, pod: &str) {
        let mut seen = self.seen.lock();
        if seen.pod != pod {
            *seen = Seen {
                pod: pod.to_owned(),
                trouble: seen.trouble.take(),
                ..Seen::default()
            };
        }
    }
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

/// What to make of a pod asked for `elapsed` ms ago. At five minutes it stays only when it is
/// ready, or will be by ten at the speed it downloads; at ten it goes.
#[expect(
    clippy::cast_precision_loss,
    reason = "bytes and milliseconds far below what a double counts exactly"
)]
fn judge(elapsed: i64, toolkit: bool, download: Option<&Download>) -> Verdict {
    if toolkit && download.is_none_or(|d| d.whole) {
        return Verdict::Ready;
    }
    if elapsed >= READY_WITHIN {
        return Verdict::Slow;
    }
    if elapsed < JUDGED_AFTER {
        return Verdict::Wait;
    }
    let Some(download) = download.filter(|_| toolkit) else {
        return Verdict::Slow;
    };
    // not measured yet, as when Nektar has just started: a little longer
    let Some(speed) = download.speed() else {
        return Verdict::Wait;
    };
    let left = download.total.saturating_sub(download.done) as f64;
    let ready_at = elapsed as f64 + left / speed.max(1.0) * 1000.0;
    if ready_at <= READY_WITHIN as f64 {
        Verdict::Wait
    } else {
        Verdict::Slow
    }
}

/// Tends the pods until the task is ended, with the server. With none, it asks RunPod nothing.
pub fn watch(app: &Arc<App>) -> JoinHandle<()> {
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
    let open = rental.filter(|rental| rental.closed.is_none());
    if live.is_empty() && open.is_none() {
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
        now: app.clock.now_ms(),
    };
    let done = match (live.into_iter().next(), open) {
        (Some(pod), rental) => {
            app.pods.look_at(&pod.name);
            step.pod(pod, rental).await?
        }
        (None, Some(rental)) => step.rent(rental).await?,
        (None, None) => Ok(()),
    };
    app.pods.trouble(done.err());
    Ok(true)
}

/// What a step came to: done, or what stands in the way until the next.
type Done = Result<Result<(), String>, Error>;

struct Step<'a> {
    app: &'a Arc<App>,
    runpod: RunPod,
    now: i64,
}

impl Step<'_> {
    async fn pod(&self, pod: Pod, rental: Option<Rental>) -> Done {
        let Some(id) = pod.runpod_id.clone() else {
            return self.find(pod).await;
        };
        // a pod whose approval is over has no business running
        let Some(rental) = rental.filter(|_| pod.state != PodState::Ending) else {
            return self.terminate(&pod, &id).await;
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
        let status = match self.runpod.pod(&id).await {
            Ok(found) if found.is_gone() => None,
            Ok(found) => Some(found.status),
            Err(failed) if failed.is(StatusCode::NOT_FOUND) => None,
            Err(failed) => return Ok(Err(failed.why)),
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

    /// Closes the approval, and has its pod end at once.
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

    async fn starting(&self, pod: &Pod, id: &str, rental: &Rental) -> Done {
        let answers = self.app.pods.seen(Some(&pod.name)).toolkit;
        if !answers {
            let address = super::toolkit_address(&self.app.config, id);
            match self.runpod.toolkit(&address, &pod.password).await {
                Toolkit::NotYet => {}
                Toolkit::Up => self.app.pods.seen.lock().toolkit = true,
                Toolkit::Open => {
                    let why = "AI Toolkit let Nektar in without the password, as it would anyone. \
                               Its image is too old, or the template overrides it.";
                    return self.end(rental, why.to_owned()).await;
                }
            }
        }
        let model = rental.approved.model.as_deref().and_then(base_model);
        if let Some(model) = model {
            let written = self.runpod.run(id, &model.measure()).await;
            let mut seen = self.app.pods.seen.lock();
            let download = seen.download.get_or_insert_with(|| Download {
                total: model.bytes,
                ..Download::default()
            });
            if let Some(written) = written {
                let mut lines = written.lines();
                let done = lines.next().and_then(|n| n.trim().parse().ok());
                let whole = written.lines().any(|line| line.trim() == "whole");
                download.look(self.now, done.unwrap_or_default(), whole);
            }
        }
        let seen = self.app.pods.seen(Some(&pod.name));
        match judge(self.now - pod.created, seen.toolkit, seen.download.as_ref()) {
            Verdict::Wait => Ok(Ok(())),
            Verdict::Slow => {
                let why = if seen.toolkit {
                    "The base model downloaded too slowly."
                } else {
                    "AI Toolkit wasn't up in time."
                };
                self.give_up(pod, why).await
            }
            Verdict::Ready => {
                let (name, now) = (pod.name.clone(), self.now);
                self.app
                    .store
                    .run(move |store| store.pod_ready(&name, now))
                    .await?;
                Ok(Ok(()))
            }
        }
    }

    async fn ready(&self, pod: &Pod, id: &str, rental: &Rental) -> Done {
        let idle = i64::from(rental.approved.idle_minutes) * MINUTE;
        if pod.idle_since.is_some_and(|since| self.now - since >= idle) {
            return self
                .end(rental, "It had nothing to train.".to_owned())
                .await;
        }
        let ahead = (self.now + LEASE).min(rental.cap_reached(pod.price, self.now));
        if pod.stop_at - self.now >= LEASE_LEFT || ahead <= pod.stop_at + MINUTE {
            return Ok(Ok(()));
        }
        if let Err(failed) = self.runpod.lease(id, ahead).await {
            return Ok(Err(failed.why));
        }
        let name = pod.name.clone();
        self.app
            .store
            .run(move |store| store.pod_leased(&name, ahead))
            .await?;
        Ok(Ok(()))
    }

    /// Rents a pod for an approval that has none: its first, or the one after a slow one.
    async fn rent(&self, rental: Rental) -> Done {
        if rental.pods.len() >= MOST_PODS {
            let why = format!("{MOST_PODS} pods were tried, and none got ready.");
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
            Stop::ForNow(why) if self.now - since >= GPU_WITHIN => {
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
            if cap - self.now <= READY_WITHIN + WRAP_UP {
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
            stop_at: (self.now + LEASE).min(cap),
            ended: None,
            slow: false,
            why: None,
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
            judge(now, true, Some(&download(now, speed)))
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
    }

    #[test]
    fn a_pod_without_ai_toolkit_at_five_minutes_goes_whatever_it_downloaded() {
        let (before, at) = (JUDGED_AFTER - 1, JUDGED_AFTER);
        assert_eq!(judge(before, false, None), Verdict::Wait);
        assert_eq!(judge(at, false, None), Verdict::Slow);
        assert_eq!(judge(at, false, Some(&download(at, 200))), Verdict::Slow);
        assert_eq!(judge(at, true, None), Verdict::Ready);
    }

    #[test]
    fn a_speed_not_measured_yet_gets_a_little_longer_but_not_past_ten_minutes() {
        let mut fresh = Download {
            total: 26 * GB,
            ..Download::default()
        };
        fresh.look(6 * MINUTE, 20 * GB, false);
        assert_eq!(judge(6 * MINUTE, true, Some(&fresh)), Verdict::Wait);
        assert_eq!(judge(READY_WITHIN, true, Some(&fresh)), Verdict::Slow);
        // and one that finished while Nektar was off is ready, however late that is seen
        fresh.look(60 * MINUTE, 26 * GB, true);
        assert_eq!(judge(60 * MINUTE, true, Some(&fresh)), Verdict::Ready);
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
