//! What ComfyUI has on the GPU, for the chats that share the card with it (gpu.rs): whether it
//! has work, and its models freed before a chat's model loads. A ComfyUI that doesn't answer has
//! nothing there, so nothing here is an error.

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio::time::sleep;

use super::answers::{Queue, gpu_bytes};
use super::client::{Comfy, url};
use crate::answers::note;
use crate::http::{Answer, JsonBody};
use crate::telemetry::http::SendTraced;

/// How often ComfyUI is asked while something waits for it.
pub const POLL: Duration = Duration::from_millis(500);
/// How long a question to ComfyUI may take, while a chat waits for the answer.
const ASK_TIMEOUT: Duration = Duration::from_secs(3);
/// How long ComfyUI may take to free its models.
const FREE_TIMEOUT: Duration = Duration::from_secs(10);
/// What ComfyUI may keep of the card once it has freed its models: PyTorch's own.
const FREED_BYTES: u64 = 1 << 30;

impl Comfy {
    /// Whether ComfyUI has a workflow running or queued. False when it doesn't answer: then it
    /// has nothing on the GPU. An answer Nektar can't read is taken for no work too, and said
    /// in the log: what is at that address mustn't keep every chat waiting.
    pub async fn is_busy(&self, base: &str) -> bool {
        let Some(queue) = self.ask(base, "/queue").await else {
            return false;
        };
        Queue::read(&queue).len() > 0
    }

    /// Asks ComfyUI to free its models and the memory PyTorch keeps (`POST /free`), and waits
    /// until it has, as before a model loads. Its worker does it between workflows, so it takes
    /// a moment.
    pub async fn free(&self, base: &str) {
        let asked = self
            .client
            .post(url(base, "/free"))
            .json_body(&json!({"unload_models": true, "free_memory": true}))
            .timeout(ASK_TIMEOUT)
            .send_traced()
            .await;
        if asked.is_err() {
            return;
        }
        let started = Instant::now();
        while started.elapsed() < FREE_TIMEOUT {
            match self.held(base).await {
                Some(bytes) if bytes > FREED_BYTES => sleep(POLL).await,
                _ => return,
            }
        }
        tracing::warn!(
            "ComfyUI still holds GPU memory after {} s; loading anyway",
            FREE_TIMEOUT.as_secs()
        );
    }

    /// The GPU memory ComfyUI's PyTorch holds, on all its devices; none when it doesn't say.
    async fn held(&self, base: &str) -> Option<u64> {
        let stats = self.ask(base, "/system_stats").await?;
        gpu_bytes(&stats)
    }

    /// ComfyUI's JSON answer at `path`, whatever its status; none when it doesn't answer.
    async fn ask(&self, base: &str, path: &str) -> Option<Value> {
        let request = self.client.get(url(base, path)).timeout(ASK_TIMEOUT);
        let answer = Answer::of(request.send_traced().await).await.ok()?;
        let read = answer.json().ok();
        if read.is_none() {
            note("ComfyUI", &format!("its answer to {path} isn't JSON"));
        }
        read
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use axum::routing::{get, post};

    use super::*;

    /// A stand-in that answers `queue` and `stats`, and its address.
    async fn start(queue: &str, stats: &str) -> String {
        let (queue, stats) = (queue.to_owned(), stats.to_owned());
        let app = axum::Router::new()
            .route("/queue", get(|| async { queue }))
            .route("/system_stats", get(|| async { stats }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        url
    }

    #[tokio::test]
    async fn comfyui_is_busy_while_it_has_a_job() {
        let comfy = Comfy::default();
        let job = r#"[1, "a", {}, {}, []]"#;
        for (queue, is_busy) in [
            (
                format!(r#"{{"queue_running": [{job}], "queue_pending": []}}"#),
                true,
            ),
            (
                format!(r#"{{"queue_running": [], "queue_pending": [{job}]}}"#),
                true,
            ),
            (
                r#"{"queue_running": [], "queue_pending": []}"#.to_owned(),
                false,
            ),
            // a job in another shape still has the GPU
            (r#"{"queue_running": [{"id": "a"}]}"#.to_owned(), true),
            // no queue as Nektar knows it: the chat goes on
            (r#"{"detail": "Not Found"}"#.to_owned(), false),
            ("<html>".to_owned(), false),
        ] {
            let base = start(&queue, "{}").await;
            assert_eq!(comfy.is_busy(&base).await, is_busy, "{queue}");
        }
        assert!(!comfy.is_busy("http://127.0.0.1:9").await);
    }

    #[tokio::test]
    async fn what_comfyui_holds_is_known_only_when_it_says() {
        let comfy = Comfy::default();
        let held = r#"{"devices": [{"torch_vram_total": 5}, {"torch_vram_total": 6}]}"#;
        let base = start("{}", held).await;
        assert_eq!(comfy.held(&base).await, Some(11));
        let base = start("{}", r#"{"devices": [{"vram": 5}]}"#).await;
        assert_eq!(comfy.held(&base).await, None);
    }

    #[tokio::test]
    async fn a_model_loads_once_comfyui_has_let_go_of_the_card() {
        let asked = Arc::new(AtomicUsize::new(0));
        let stats = {
            let asked = asked.clone();
            // its worker frees them after a moment
            get(async move || match asked.fetch_add(1, Ordering::Relaxed) {
                0 => r#"{"devices": [{"torch_vram_total": 9000000000}]}"#,
                _ => r#"{"devices": [{"torch_vram_total": 500000000}]}"#,
            })
        };
        let app = axum::Router::new()
            .route("/free", post(|| async {}))
            .route("/system_stats", stats);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        Comfy::default().free(&url).await;
        assert_eq!(asked.load(Ordering::Relaxed), 2);
    }
}
