//! The end of a pod whose approval is over: it gives what was trained on it (fetch.rs), and only
//! then is terminated. One that RunPod stopped is started again for that, and when nothing comes of
//! it, it stays stopped until the user says what to do.

use super::*;

/// How long a pod to end may go without AI Toolkit answering, before it is stopped and started
/// again.
const SILENT_FOR: i64 = 5 * MINUTE;
/// How often a stopped pod is started again by itself, for what is on it.
const STARTS: u32 = 1;
/// How long starting one is tried.
const START_WITHIN: i64 = 30 * MINUTE;
/// How long a training may take to leave a checkpoint, asked to as its pod ends.
const SAVE_WITHIN: i64 = 90_000;

impl Step<'_> {
    /// Has a pod whose approval is over give what was trained on it, and terminates it.
    pub(super) async fn wind_up(
        &self,
        pod: &Pod,
        id: &str,
        status: Result<Option<String>, String>,
        rental: Option<Rental>,
    ) -> Done {
        let left = self.left_on(pod).await?;
        let Some(rental) = rental.filter(|_| !left.is_empty()) else {
            return self.terminate(pod, id).await;
        };
        match status {
            Err(why) => Ok(Err(why)),
            Ok(None) => match self.is_gone(id).await {
                Ok(true) => self.gone(pod).await,
                Ok(false) => Ok(Err("RunPod doesn't find the pod it lists.".to_owned())),
                Err(why) => Ok(Err(why)),
            },
            Ok(Some(status)) if status == "EXITED" || status == "ERROR" => {
                self.start_again(pod, id, &rental, &left).await
            }
            Ok(Some(_)) => self.empty(pod, id, &rental).await,
        }
    }

    /// How long a pod that is to end has to give what was trained on it, before RunPod stops it.
    fn fetch_within(&self) -> i64 {
        minutes(self.settings.limits.fetch_minutes)
    }

    /// The trainings that may have left something on the pod that isn't here.
    async fn left_on(&self, pod: &Pod) -> Result<Vec<Training>, Error> {
        if pod.slow || pod.leave_files {
            return Ok(Vec::new());
        }
        let name = pod.name.clone();
        let given = self.app.store.run(move |store| store.trainings_on(&name));
        let mut left = given.await?;
        // one that stopped may have gone on further than was seen
        let unseen = pod.stopped.is_some() || pod.restarted.is_some();
        left.retain(|t| t.files == Files::Some && t.job.is_some() && (t.step > 0 || unseen));
        Ok(left)
    }

    /// Starts a stopped pod, for what was trained on it.
    async fn start_again(&self, pod: &Pod, id: &str, rental: &Rental, left: &[Training]) -> Done {
        if pod.stopped.is_none() {
            // RunPod may take a moment to have it running, or it failed: it is stopped, to be
            // started like any other
            if pod
                .restarted
                .is_some_and(|at| self.now - at < SETTLED_AFTER)
            {
                return Ok(Ok(()));
            }
            let (name, now) = (pod.name.clone(), self.now);
            let store = &self.app.store;
            store
                .run(move |store| store.pod_stopped(&name, now))
                .await?;
            self.app.pods.nudge();
            return Ok(Ok(()));
        }
        let cap = rental.cap_reached(pod.price, self.now);
        let wont_start = self.app.pods.seen(Some(&pod.name)).wont_start;
        let why = if cap - self.now < WRAP_UP {
            Some("What is left of its cap doesn't pay for starting it again.".to_owned())
        } else if pod.starts >= STARTS {
            Some("It was started again for them once, and they couldn't be fetched.".to_owned())
        } else if wont_start.is_some_and(|since| self.now - since >= START_WITHIN) {
            Some("RunPod couldn't start it again.".to_owned())
        } else {
            None
        };
        if let Some(why) = why {
            let names: Vec<&str> = left.iter().map(|t| t.name.as_str()).collect();
            let trouble = format!(
                "{} is stopped, with files on its disk that aren't fetched, of {}. {why}",
                pod.name,
                names.join(", ")
            );
            self.app.pods.seen.lock().stuck = Some(why);
            return Ok(Err(trouble));
        }
        let stop_at = (self.now + self.fetch_within()).min(cap);
        if let Err(failed) = self.runpod.start(id, stop_at).await {
            self.app.pods.seen.lock().wont_start.get_or_insert(self.now);
            return Ok(Err(format!(
                "{} isn't started again yet, to fetch what is on it: {}",
                pod.name, failed.why
            )));
        }
        let (name, now) = (pod.name.clone(), self.now);
        self.app
            .store
            .run(move |store| store.pod_restarted(&name, now, Some(stop_at)))
            .await?;
        let mut seen = self.app.pods.seen.lock();
        (seen.missed, seen.wont_start, seen.stuck) = (None, None, None);
        Ok(Ok(()))
    }

    /// Fetches what is on a pod that is to end, and writes down once that is all.
    async fn empty(&self, pod: &Pod, id: &str, rental: &Rental) -> Done {
        let within = self.now + self.fetch_within();
        // one started by other means than Nektar's may have no time to stop at
        if pod.stop_at > within || pod.stop_at <= self.now {
            let within = within.min(rental.cap_reached(pod.price, self.now));
            if let Err(failed) = self.runpod.lease(id, within).await {
                return Ok(Err(failed.why));
            }
            let name = pod.name.clone();
            let store = &self.app.store;
            store
                .run(move |store| store.pod_leased(&name, within))
                .await?;
        }
        let toolkit = match self.toolkit(pod, id) {
            Ok(toolkit) => toolkit,
            Err(why) => return Ok(Err(why)),
        };
        let look = match self.look(pod, &toolkit).await? {
            Ok(look) => look,
            Err(failed) => {
                let missed = self.app.pods.seen(Some(&pod.name)).missed;
                let silent = missed.is_some_and(|(_, since)| self.now - since >= SILENT_FOR);
                // its files are on the volume disk, and AI Toolkit begins anew with a start
                if silent && pod.starts < STARTS {
                    if let Err(failed) = self.runpod.stop(id).await {
                        return Ok(Err(failed.why));
                    }
                    self.app.pods.nudge();
                }
                return Ok(Err(failed.why));
            }
        };
        let near_cap = self.now >= rental.cap_reached(pod.price, self.now) - WRAP_UP;
        let saving = near_cap && self.last_save(pod, &toolkit, &look.jobs).await?;
        let fetched = self.fetch(pod, &toolkit, &look.jobs, true).await?;
        if let Some(why) = fetched.trouble {
            return Ok(Err(why));
        }
        // AI Toolkit isn't steady at first, and may say that there is nothing
        let settled = pod
            .restarted
            .is_none_or(|at| self.now - at >= SETTLED_AFTER);
        if !fetched.left && !saving && settled {
            let name = pod.name.clone();
            let store = &self.app.store;
            store.run(move |store| store.pod_emptied(&name)).await?;
            self.app.pods.nudge();
        }
        Ok(Ok(()))
    }

    /// Has the training that runs leave a checkpoint of how far it is, as its pod ends for its
    /// cap. Whether that is still to come.
    async fn last_save(&self, pod: &Pod, toolkit: &Toolkit, jobs: &[Job]) -> Result<bool, Error> {
        let running = jobs.iter().find(|job| is_running(&job.status));
        let Some(job) = running.filter(|job| job.step > 0) else {
            return Ok(false);
        };
        let asked = self.app.pods.seen(Some(&pod.name)).saving;
        let Some((id, step, at)) = asked.filter(|(id, ..)| *id == job.id) else {
            // one that can't be asked is asked at the next look
            if toolkit.save_now(&job.id).await.is_ok() {
                let asked = (job.id.clone(), job.step, self.now);
                self.app.pods.seen.lock().saving = Some(asked);
            }
            return Ok(true);
        };
        if self.now - at >= SAVE_WITHIN {
            return Ok(false);
        }
        let name = pod.name.clone();
        let came = self.app.store.run(move |store| {
            let given = store.trainings_on(&name)?;
            let Some(training) = given.iter().find(|t| t.job.as_ref() == Some(&id)) else {
                return Ok(true);
            };
            let files = store.training_files(&training.id)?;
            Ok(files.iter().any(|file| {
                file.run == training.run && file.kind == FileKind::Lora && file.step >= step
            }))
        });
        Ok(!came.await?)
    }
}
