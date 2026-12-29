//! Replies that can be steered: pages that answer only once let, and the messages sent meanwhile.

use super::*;

/// Web pages at `gated.test` that answer once let: each needs a permit. Counts the pages asked
/// for.
pub(super) struct SlowPages {
    pub(super) served: Served,
    pub(super) let_go: std::sync::Arc<tokio::sync::Semaphore>,
    asked: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl SlowPages {
    pub(super) async fn start() -> Self {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        let let_go = Arc::new(tokio::sync::Semaphore::new(0));
        let asked = Arc::new(AtomicUsize::new(0));
        let (gate, count) = (let_go.clone(), asked.clone());
        let page = move |axum::extract::Path(name): axum::extract::Path<String>| {
            let (gate, count) = (gate.clone(), count.clone());
            async move {
                count.fetch_add(1, Ordering::SeqCst);
                gate.acquire().await.unwrap().forget();
                axum::response::Html(format!(
                    "<html><head><title>Page {name}</title></head><body><p>The text of page \
                     {name}, which says something.</p></body></html>"
                ))
            }
        };
        let app = axum::Router::new().route("/{name}", axum::routing::get(page));
        SlowPages {
            served: serve(0, app).await.unwrap(),
            let_go,
            asked,
        }
    }

    pub(super) fn asked(&self) -> usize {
        self.asked.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Waits until `n` pages have been asked for.
    pub(super) async fn asked_for(&self, n: usize) {
        eventually(format!("{n} pages are asked for"), async || {
            found_if(self.asked() >= n, self.asked())
        })
        .await;
    }
}

/// A server whose model may open the slow pages.
pub(super) async fn steerable() -> (Nektar, SlowPages) {
    let pages = SlowPages::start().await;
    let nektar = nektar_with(Options {
        web_resolve: vec![("gated.test".to_owned(), pages.served.addr)],
        ..Options::default()
    })
    .await;
    (nektar, pages)
}

pub(super) fn open_page(name: &str) -> (&'static str, Value) {
    ("open", json!({"url": format!("http://gated.test/{name}")}))
}

/// The model the steered replies are written with.
pub(super) const STEERED_WITH: &str = "qwen3:0.6b";

/// Starts a turn that searches the web, in conversation "chat".
pub(super) async fn start_steerable(
    nektar: &Nektar,
    q: &str,
    parent: Option<&str>,
    r: &str,
) -> String {
    let settings = json!({"model": STEERED_WITH, "web": true});
    let start = turn_request("chat", question(q, parent, "Read them."), r, settings);
    let started = call(nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    started.json()["turn"].as_str().unwrap().to_owned()
}

/// Queues message `id` after reply `after`, to steer it, with `other` fields of its own.
pub(super) async fn steer_with(nektar: &Nektar, id: &str, after: &str, other: Value) -> Value {
    let mut message = json!({
        "id": id, "after": after, "content": format!("Steer {id}"), "skill": null, "steer": true,
        "settings": {"model": STEERED_WITH, "web": true},
    });
    for (key, value) in other.as_object().unwrap() {
        message[key] = value.clone();
    }
    let asked = json!({
        "conversation": {"id": "chat", "title": "Turns", "created": 1, "updated": 1,
                         "promptId": null},
        "message": message,
    });
    let saved = call(nektar, "POST", "/queue", Some(asked), &PAGE).await;
    assert_eq!(saved.status, 200, "{}", saved.text());
    saved.json()
}

/// The steer events among a turn's.
pub(super) fn steers_of(events: &[Value]) -> Vec<&Value> {
    events.iter().filter(|e| e["type"] == "steer").collect()
}

/// Sends queued message `id` now.
pub(super) async fn send_it_now(nektar: &Nektar, id: &str) {
    let sent = call(nektar, "POST", &format!("/queue/{id}/send"), None, &PAGE).await;
    assert_eq!(sent.status, 204, "{}", sent.text());
}

/// Starts a turn asked to answer slowly, a piece every `pace` ms.
pub(super) async fn start_slow(nektar: &Nektar, pace: u64) -> String {
    nektar.flm.set_delay(Duration::from_millis(pace));
    let settings = json!({"model": STEERED_WITH, "web": true});
    let start = turn_request("chat", question("q1", None, "slow please"), "r1", settings);
    let started = call(nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    started.json()["turn"].as_str().unwrap().to_owned()
}
