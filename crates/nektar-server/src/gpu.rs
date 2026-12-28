//! Sharing the GPU with ComfyUI. Side by side, as the settings have it by default, each keeps
//! its models on the card, and nektar does nothing. A card that can't hold a chat model and an
//! image model's work at once hands the GPU over, one at a time (Settings → llama.cpp):
//!
//! Every reply from a llama.cpp model holds a share of the GPU while it streams ([`GpuShare`]).
//! Before ComfyUI runs a workflow, its extension (`deploy/comfyui/nektar_gpu`) asks nektar for
//! the whole GPU (`POST /gpu/free`): that waits for the replies in flight to end, then frees
//! llama.cpp's model. A chat that comes while ComfyUI has work waits for it to finish, then asks
//! ComfyUI to free its models (`POST /free`) before loading its own.
//!
//! The lock is fair: once ComfyUI waits for the GPU, a new reply waits behind it. A chat waits
//! for ComfyUI without holding a share, so the two never wait for each other.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio::sync::{OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock};
use tokio::time::sleep;

use crate::answers::note;
use crate::comfy::answers::{Queue, gpu_bytes};
use crate::telemetry::http::SendTraced;

/// A reply's share of the GPU, held while it streams.
pub type GpuShare = OwnedRwLockReadGuard<()>;

/// How often ComfyUI's queue is asked while a chat waits for it.
const POLL: Duration = Duration::from_millis(500);
/// How long a question to ComfyUI may take.
const ASK_TIMEOUT: Duration = Duration::from_secs(3);
/// How long ComfyUI may take to free its models.
const FREE_TIMEOUT: Duration = Duration::from_secs(10);
/// What ComfyUI may keep of the card once it has freed its models: PyTorch's own.
const FREED_BYTES: u64 = 1 << 30;

#[derive(Default)]
pub struct Gpu {
    client: reqwest::Client,
    lock: Arc<RwLock<()>>,
}

impl Gpu {
    /// Whether ComfyUI, at `comfy`, has a workflow running or queued. False when it doesn't
    /// answer: then it has nothing on the GPU. An answer Nektar can't read is taken for no work
    /// too, and said in the log: what is at that address mustn't keep every chat waiting.
    pub async fn comfy_busy(&self, comfy: &str) -> bool {
        let Some(queue) = self.ask(comfy, "/queue").await else {
            return false;
        };
        Queue::read(&queue).len() > 0
    }

    /// A share of the GPU for a reply from llama.cpp, once ComfyUI has no work.
    pub async fn share(&self, comfy: &str) -> GpuShare {
        loop {
            while self.comfy_busy(comfy).await {
                sleep(POLL).await;
            }
            let share = self.lock.clone().read_owned().await;
            // a workflow that came meanwhile goes first
            if self.comfy_busy(comfy).await {
                drop(share);
                continue;
            }
            return share;
        }
    }

    /// All of the GPU, once the replies holding a share of it have ended.
    pub async fn take(&self) -> OwnedRwLockWriteGuard<()> {
        self.lock.clone().write_owned().await
    }

    /// Asks ComfyUI to free its models and the memory PyTorch keeps (`POST /free`), and waits
    /// until it has, as before a model loads. Its worker does it between workflows, so it takes
    /// a moment.
    pub async fn free_comfy(&self, comfy: &str) {
        let asked = self
            .client
            .post(format!("{}/free", comfy.trim_end_matches('/')))
            .header("content-type", "application/json")
            .body(json!({"unload_models": true, "free_memory": true}).to_string())
            .timeout(ASK_TIMEOUT)
            .send_traced()
            .await;
        if asked.is_err() {
            return;
        }
        let started = Instant::now();
        while started.elapsed() < FREE_TIMEOUT {
            match self.comfy_gpu_bytes(comfy).await {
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
    async fn comfy_gpu_bytes(&self, comfy: &str) -> Option<u64> {
        let stats = self.ask(comfy, "/system_stats").await?;
        gpu_bytes(&stats)
    }

    /// ComfyUI's JSON answer at `path`; none when it doesn't answer.
    async fn ask(&self, comfy: &str, path: &str) -> Option<Value> {
        let reply = self
            .client
            .get(format!("{}{path}", comfy.trim_end_matches('/')))
            .timeout(ASK_TIMEOUT)
            .send_traced()
            .await
            .ok()?;
        let read = serde_json::from_slice(&reply.bytes().await.ok()?).ok();
        if read.is_none() {
            note("ComfyUI", &format!("its answer to {path} isn't JSON"));
        }
        read
    }
}

#[cfg(test)]
mod tests {
    use axum::routing::get;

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
        let gpu = Gpu::default();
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
            let comfy = start(&queue, "{}").await;
            assert_eq!(gpu.comfy_busy(&comfy).await, is_busy, "{queue}");
        }
        assert!(!gpu.comfy_busy("http://127.0.0.1:9").await);
    }

    #[tokio::test]
    async fn what_comfyui_holds_is_known_only_when_it_says() {
        let gpu = Gpu::default();
        let held = r#"{"devices": [{"torch_vram_total": 5}, {"torch_vram_total": 6}]}"#;
        let comfy = start("{}", held).await;
        assert_eq!(gpu.comfy_gpu_bytes(&comfy).await, Some(11));
        let comfy = start("{}", r#"{"devices": [{"vram": 5}]}"#).await;
        assert_eq!(gpu.comfy_gpu_bytes(&comfy).await, None);
    }
}
