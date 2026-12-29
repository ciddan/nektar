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

use tokio::sync::{OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock};
use tokio::time::sleep;

use crate::comfy::{COMFY_POLL, Comfy};

/// A reply's share of the GPU, held while it streams.
pub type GpuShare = OwnedRwLockReadGuard<()>;

#[derive(Default)]
pub struct Gpu {
    lock: Arc<RwLock<()>>,
}

impl Gpu {
    /// A share of the GPU for a reply from llama.cpp, once ComfyUI, at `base`, has no work.
    pub async fn share(&self, comfy: &Comfy, base: &str) -> GpuShare {
        loop {
            while comfy.is_busy(base).await {
                sleep(COMFY_POLL).await;
            }
            let share = self.lock.clone().read_owned().await;
            // a workflow that came meanwhile goes first
            if comfy.is_busy(base).await {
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
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use axum::routing::get;

    use super::*;

    /// How often ComfyUI is asked before a chat has its share, when its queue is `busy` or not
    /// at each question in turn, and empty after those.
    async fn asked(busy: &'static [bool]) -> usize {
        let asked = Arc::new(AtomicUsize::new(0));
        let queue = {
            let asked = asked.clone();
            get(async move || {
                let at = asked.fetch_add(1, Ordering::Relaxed);
                if busy.get(at) == Some(&true) {
                    r#"{"queue_running": [[1, "a"]], "queue_pending": []}"#
                } else {
                    r#"{"queue_running": [], "queue_pending": []}"#
                }
            })
        };
        let app = axum::Router::new().route("/queue", queue);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        Gpu::default().share(&Comfy::default(), &url).await;
        asked.load(Ordering::Relaxed)
    }

    #[tokio::test]
    async fn a_chat_waits_for_comfyui_s_work_and_for_work_that_comes_as_it_takes_the_gpu() {
        // once before it takes its share, and once with it
        assert_eq!(asked(&[]).await, 2);
        assert_eq!(asked(&[true]).await, 3);
        // a workflow that came between the two goes first
        assert_eq!(asked(&[false, true]).await, 4);
    }
}
