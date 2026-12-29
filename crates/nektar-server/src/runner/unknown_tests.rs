//! A router whose words Nektar doesn't all know: what loaded before still loads, and an error
//! names the word.

use std::collections::VecDeque;
use std::sync::Arc;

use axum::extract::State;
use axum::routing::{get, post};
use parking_lot::Mutex;
use serde_json::{Value, json};

use super::router::LoadState;
use super::{Runner, Runners, Upstream, too_long};

/// The states its one model has, each time the list is asked; the last one stays.
type States = Arc<Mutex<VecDeque<&'static str>>>;

async fn list(State(states): State<States>) -> axum::Json<Value> {
    let mut states = states.lock();
    let state = match states.len() {
        1 => states[0],
        _ => states.pop_front().unwrap(),
    };
    axum::Json(json!({"data": [{"id": "m", "status": {"value": state}}]}))
}

async fn router(states: &[&'static str]) -> Runners {
    let states: States = Arc::new(Mutex::new(states.iter().copied().collect()));
    let app = axum::Router::new()
        .route("/v1/models", get(list))
        .route("/models/load", post(|| async { axum::Json(json!({})) }))
        .with_state(states);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    let upstream = Upstream::new(&url, "llama-server").unwrap();
    Runners::new(Some(upstream), None, None, None)
}

#[tokio::test]
async fn a_state_nektar_doesn_t_know_is_waited_out_on_the_way_to_loaded() {
    let runners = router(&["resting", "resting", "warming", "loaded"]).await;
    assert!(runners.load_llama("m", Vec::new).await.unwrap() > 0.0);

    // it isn't loaded, so the page is told of a load, and there is nothing to free
    let runners = router(&["resting"]).await;
    assert!(runners.will_load(Runner::Llama, Some("m")).await);
    assert_eq!(runners.free_llama(false).await, Ok(()));
    assert_eq!(runners.list_llama().await.unwrap()[0]["loaded"], false);
    let state = LoadState::Unknown("resting".into());
    let listed = runners.raw_llama_models().await.unwrap();
    assert_eq!(listed[0].state, Some(state));
}

#[tokio::test]
async fn a_load_that_ends_in_a_state_nektar_doesn_t_know_names_it() {
    let runners = router(&["unloaded", "unloaded", "loading", "parked"]).await;
    let why = runners.load_llama("m", Vec::new).await.unwrap_err();
    assert_eq!(
        why,
        "llama-server stopped loading m: its state is now \"parked\", which Nektar doesn't know."
    );
}

#[test]
fn a_load_that_takes_too_long_names_the_state_nektar_doesn_t_know() {
    let said = "llama-server took more than 10 minutes to load m.";
    assert_eq!(too_long("m", None), said);
    assert_eq!(
        too_long("m", Some("warming")),
        format!("{said} It gave its state as \"warming\", which Nektar doesn't know.")
    );
}
