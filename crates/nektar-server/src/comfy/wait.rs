//! Waiting for a job ComfyUI runs: it is asked where the job is until the job has ended, and a
//! question it leaves unanswered now and then is asked again.

use std::time::{Duration, Instant};

use serde_json::{Map, Value};

use super::client::{Comfy, JobState, Made, Place};
use crate::sandbox::spoken;

/// How many questions in a row ComfyUI may leave unanswered before the job is given up. One
/// that timed out, or met a broken connection, says nothing of a job that takes minutes.
pub(super) const MISSES: u32 = 5;

/// Said of a job given up while ComfyUI's answers didn't tell Nektar where it was: it may still
/// be there, as only a job that was found can be stopped.
const UNREAD: &str = "ComfyUI's queue isn't as Nektar knows it, so the job may still be there.";

impl Comfy {
    /// Waits for job `id` to end, telling `progress` where it is as that changes, for at most
    /// `limit`. Answers its pictures, or why it made none. `graph` is the workflow it runs, for
    /// the node marked `@output` (`chosen`, in client.rs). A job given up, for its time or for
    /// ComfyUI's silence, is stopped first, so that it doesn't keep the GPU for no one.
    pub async fn wait(
        &self,
        base: &str,
        id: &str,
        graph: &Map<String, Value>,
        limit: Duration,
        mut progress: impl FnMut(&JobState),
    ) -> Result<Vec<Made>, String> {
        let start = Instant::now();
        let mut last = None;
        let mut missed = 0;
        let mut unread = false;
        loop {
            match self.place(base, id).await {
                Ok(Place::At(JobState::Done)) => {
                    let span = tracing::info_span!("collect pictures");
                    let pictures = self.pictures(base, id, graph);
                    return tracing::Instrument::instrument(pictures, span).await;
                }
                Ok(place) => {
                    missed = 0;
                    unread = place == Place::Unread;
                    let state = match place {
                        Place::At(state) => state,
                        // the history tells when it has ended: ask again
                        Place::Between | Place::Unread => JobState::Running,
                    };
                    if last.as_ref() != Some(&state) {
                        progress(&state);
                        last = Some(state);
                    }
                }
                Err(why) => {
                    missed += 1;
                    if missed >= MISSES {
                        self.cancel(base, id).await;
                        return Err(why);
                    }
                    tracing::warn!("where ComfyUI's job {id} is, to be asked again: {why}");
                }
            }
            if start.elapsed() > limit {
                self.cancel(base, id).await;
                let why = format!(
                    "The picture took longer than {} and was stopped.",
                    spoken(limit)
                );
                return Err(if unread {
                    format!("{why} {UNREAD}")
                } else {
                    why
                });
            }
            tokio::time::sleep(self.poll).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Arc;

    use axum::extract::State;
    use axum::http::StatusCode;
    use axum::routing::{get, post};
    use parking_lot::Mutex;
    use serde_json::json;

    use super::*;

    /// A stand-in ComfyUI that runs job-1: it leaves questions about the job unanswered when
    /// told to, and stops the job when asked.
    #[derive(Default)]
    struct Fake {
        /// whether each of the next questions about the job gets an answer, in turn
        answers: VecDeque<bool>,
        /// how many questions it was asked about the job
        asked: usize,
        /// how many times yet its pictures aren't given
        no_picture: usize,
        /// after those, the job has ended, with a picture
        done: bool,
        /// its queue, in place of the one with the job in it
        queue: Option<Value>,
        /// how the job's history says it ended, in place of "success"
        status: Option<Value>,
        /// what it was told to stop
        stopped: Vec<Value>,
    }

    type Shared = Arc<Mutex<Fake>>;

    async fn history(State(fake): State<Shared>) -> Result<axum::Json<Value>, StatusCode> {
        let mut fake = fake.lock();
        fake.asked += 1;
        let running = match fake.answers.pop_front() {
            Some(false) => return Err(StatusCode::INTERNAL_SERVER_ERROR),
            Some(true) => true,
            None => !fake.done,
        };
        Ok(axum::Json(if running {
            json!({})
        } else {
            let image = json!({"filename": "fox.png", "subfolder": "", "type": "output"});
            let status = fake.status.clone();
            let status = status.unwrap_or_else(|| json!({"status_str": "success"}));
            json!({"job-1": {"status": status,
                             "outputs": {"9": {"images": [image]}}}})
        }))
    }

    async fn queue(State(fake): State<Shared>) -> axum::Json<Value> {
        let fake = fake.lock();
        if let Some(queue) = &fake.queue {
            return axum::Json(queue.clone());
        }
        let running = if fake.stopped.is_empty() {
            json!([[1, "job-1", {}, {}, []]])
        } else {
            json!([])
        };
        axum::Json(json!({"queue_running": running, "queue_pending": []}))
    }

    async fn view(State(fake): State<Shared>) -> Result<&'static str, StatusCode> {
        let left = &mut fake.lock().no_picture;
        if *left > 0 {
            *left -= 1;
            return Err(StatusCode::INTERNAL_SERVER_ERROR);
        }
        Ok("a fox")
    }

    /// Starts the stand-in; answers it, a ComfyUI client that asks it often, and its address.
    async fn start(fake: Fake) -> (Shared, Comfy, String) {
        let fake = Arc::new(Mutex::new(fake));
        let app = axum::Router::new()
            .route("/history/{id}", get(history))
            .route("/queue", get(queue))
            .route("/view", get(view))
            .route(
                "/interrupt",
                post(|State(fake): State<Shared>, body: String| async move {
                    let told = serde_json::from_str(&body).unwrap();
                    fake.lock().stopped.push(told);
                }),
            )
            .with_state(fake.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        let mut comfy = Comfy::default();
        comfy.poll = Duration::from_millis(5);
        (fake, comfy, url)
    }

    /// As many questions unanswered as ComfyUI may leave in a row, or `more` than that.
    fn unanswered(more: usize) -> Vec<bool> {
        vec![false; MISSES as usize - 1 + more]
    }

    #[tokio::test]
    async fn questions_comfyui_leaves_unanswered_are_asked_again_and_the_picture_still_comes() {
        // twice as many as it may leave in a row, with one answered between them
        let answers = [unanswered(0), vec![true], unanswered(0)].concat();
        let (fake, comfy, url) = start(Fake {
            answers: answers.into(),
            done: true,
            ..Fake::default()
        })
        .await;
        let mut seen = Vec::new();
        let made = comfy
            .wait(
                &url,
                "job-1",
                &Map::new(),
                Duration::from_secs(5),
                |state| {
                    seen.push(state.clone());
                },
            )
            .await;
        assert_eq!(
            made,
            Ok(vec![Made {
                filename: "fox.png".into(),
                bytes: b"a fox".to_vec()
            }])
        );
        assert_eq!(seen, [JobState::Running]);
        assert!(fake.lock().stopped.is_empty(), "nothing was stopped");
    }

    #[tokio::test]
    async fn a_job_given_up_because_comfyui_stopped_answering_is_stopped_first() {
        // one question more than it may leave unanswered; after that ComfyUI answers again, and
        // still runs the job
        let (fake, comfy, url) = start(Fake {
            answers: unanswered(1).into(),
            ..Fake::default()
        })
        .await;
        let why = comfy
            .wait(&url, "job-1", &Map::new(), Duration::from_secs(5), |_| {})
            .await
            .unwrap_err();
        assert!(why.starts_with("ComfyUI didn't answer"), "{why}");
        assert_eq!(fake.lock().stopped, [json!({"prompt_id": "job-1"})]);
    }

    #[tokio::test]
    async fn a_stop_comfyui_leaves_unanswered_at_first_is_said_again() {
        let (fake, comfy, url) = start(Fake {
            answers: unanswered(0).into(),
            ..Fake::default()
        })
        .await;
        comfy.cancel(&url, "job-1").await;
        assert_eq!(fake.lock().stopped, [json!({"prompt_id": "job-1"})]);

        // and is given up when it goes on: whoever asked for it waits
        let (fake, comfy, url) = start(Fake {
            answers: vec![false; 100].into(),
            ..Fake::default()
        })
        .await;
        comfy.cancel(&url, "job-1").await;
        assert!(fake.lock().stopped.is_empty());
        assert_eq!(fake.lock().asked, MISSES as usize);
    }

    #[tokio::test]
    async fn a_stop_goes_on_as_long_as_comfyui_answers_now_and_then() {
        // it keeps the job however often it is told, and leaves as many questions unanswered in
        // a row as it may, twice
        let (fake, comfy, url) = start(Fake {
            answers: [unanswered(0), vec![true], unanswered(0)].concat().into(),
            queue: Some(json!({"queue_running": [[1, "job-1"]], "queue_pending": []})),
            ..Fake::default()
        })
        .await;
        let told_twice = async {
            while fake.lock().stopped.len() < 2 {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        };
        tokio::select! {
            () = comfy.cancel(&url, "job-1") => panic!("it gave up"),
            () = told_twice => {}
        }
    }

    #[tokio::test]
    async fn an_ended_job_s_picture_is_asked_for_again() {
        let wait = async |fake: Fake| {
            let (fake, comfy, url) = start(fake).await;
            let limit = Duration::from_secs(5);
            let made = comfy.wait(&url, "job-1", &Map::new(), limit, |_| {}).await;
            (made.map(|made| made.len()), fake)
        };
        let ended = |no_picture| Fake {
            done: true,
            no_picture,
            ..Fake::default()
        };
        let (made, _) = wait(ended(MISSES as usize - 1)).await;
        assert_eq!(made, Ok(1));
        // a few times at most
        let (made, fake) = wait(ended(100)).await;
        let why = made.unwrap_err();
        assert!(
            why.starts_with("ComfyUI didn't answer: HTTP status"),
            "{why}"
        );
        assert_eq!(fake.lock().no_picture, 100 - MISSES as usize);
    }

    #[tokio::test]
    async fn a_job_that_takes_longer_than_it_may_is_stopped_and_says_how_long_that_is() {
        let (fake, comfy, url) = start(Fake::default()).await;
        let why = comfy
            .wait(&url, "job-1", &Map::new(), Duration::from_secs(1), |_| {})
            .await
            .unwrap_err();
        assert_eq!(
            why,
            "The picture took longer than 1 second and was stopped."
        );
        assert_eq!(fake.lock().stopped, [json!({"prompt_id": "job-1"})]);
    }

    #[tokio::test]
    async fn answers_nektar_doesn_t_know_don_t_keep_a_job_from_its_picture() {
        let (_fake, comfy, url) = start(Fake {
            answers: vec![true; MISSES as usize * 2].into(),
            done: true,
            queue: Some(json!({"jobs": ["job-1"]})),
            status: Some(json!({"status_str": "finished"})),
            ..Fake::default()
        })
        .await;
        let mut seen = Vec::new();
        let made = comfy
            .wait(&url, "job-1", &Map::new(), Duration::from_secs(5), |s| {
                seen.push(s.clone());
            })
            .await
            .unwrap();
        assert_eq!(made[0].filename, "fox.png");
        assert_eq!(seen, [JobState::Running]);
    }

    #[tokio::test]
    async fn a_job_given_up_with_a_queue_nektar_can_t_read_says_so() {
        let (fake, comfy, url) = start(Fake {
            queue: Some(json!({"queue_running": {}, "queue_pending": []})),
            ..Fake::default()
        })
        .await;
        let why = comfy
            .wait(&url, "job-1", &Map::new(), Duration::from_secs(1), |_| {})
            .await
            .unwrap_err();
        assert_eq!(
            why,
            "The picture took longer than 1 second and was stopped. ComfyUI's queue isn't as \
             Nektar knows it, so the job may still be there."
        );
        assert!(fake.lock().stopped.is_empty());
    }

    #[tokio::test]
    async fn a_job_without_a_picture_names_a_status_nektar_doesn_t_know() {
        let app = axum::Router::new().route(
            "/history/{id}",
            get(|| async {
                axum::Json(json!({"job-1": {"status": {"status_str": "partial"}, "outputs": {}}}))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        let why = Comfy::default()
            .wait(&url, "job-1", &Map::new(), Duration::from_secs(5), |_| {})
            .await
            .unwrap_err();
        assert!(
            why.starts_with("The workflow ran but ComfyUI reported no picture"),
            "{why}"
        );
        assert!(
            why.ends_with(" Its status was \"partial\", which Nektar doesn't know."),
            "{why}"
        );
    }
}
