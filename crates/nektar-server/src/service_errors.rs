//! What Nektar's own code is told of a service that doesn't do as it should, where no route says
//! it as it is: ComfyUI, a pod's AI Toolkit, the search engines and a web page, each when it isn't there,
//! hangs up, refuses, answers with something else, and breaks off. The model and the log are
//! told these, so each must stay the same to the letter (`service_errors.txt`; written anew with
//! `NEKTAR_WRITE_SERVICE_ERRORS=1`, which only a change to what is said calls for). What the
//! page is told is held by `tests/server/service_errors.rs`.

use std::fmt::Write;

use fake_flm::{Broken, BrokenService};
use serde_json::Map;

use crate::comfy::Comfy;
use crate::runpod::{self, toolkit::Toolkit};
use crate::web::{ReadLimits, WebSearch};

const KEPT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/service_errors.txt");

/// A name the stand-in web page is at, past the check that a page is on the public web.
const PAGE: &str = "page.example";

const LIMITS: ReadLimits = ReadLimits {
    page: 1000,
    text: 1000,
};

const WAYS: [(&str, Option<Broken>); 9] = [
    ("isn't there", None),
    ("hangs up", Some(Broken::HangsUp)),
    (
        "refuses",
        Some(Broken::Answers(
            500,
            r#"{"error": "it is broken", "detail": "it is broken"}"#,
        )),
    ),
    ("refuses without a word", Some(Broken::Answers(403, ""))),
    ("is asked too often", Some(Broken::Answers(429, ""))),
    (
        "answers something else",
        Some(Broken::Answers(200, "<html>")),
    ),
    ("breaks off", Some(Broken::BreaksOff)),
    ("leads round in circles", Some(Broken::Redirects("/"))),
    (
        "leads to this machine",
        Some(Broken::Redirects("http://127.0.0.1:9/")),
    ),
];

#[tokio::test]
async fn what_is_said_of_a_service_that_fails_stays_as_it_is() {
    let service = BrokenService::start(Broken::HangsUp).unwrap();
    let mut now = String::new();
    for (way, how) in WAYS {
        if let Some(how) = how {
            service.now(how);
        }
        let port = how.map_or(9, |_| service.addr.port());
        let url = format!("http://127.0.0.1:{port}");
        let mut say = |who: &str, said: String| {
            let said = said.replace(&format!(":{port}"), ":PORT");
            writeln!(now, "## {who} {way}\n{said}\n").unwrap();
        };

        let comfy = Comfy::default();
        say("ComfyUI", shown(comfy.object_info(&url).await));
        let sent = comfy.submit(&url, &Map::new(), "me", None).await;
        say("ComfyUI, sent a job,", shown(sent));
        let sent = comfy.upload(&url, "a.png", "image/png", vec![1]).await;
        say("ComfyUI, sent a picture,", shown(sent));

        let toolkit = toolkit(&url);
        say("AI Toolkit", shown(toolkit.jobs().await));
        say("AI Toolkit's file", shown(toolkit.file("/a").await));
        say(
            "AI Toolkit, first asked,",
            shown(Ok::<_, ()>(toolkit.answers().await)),
        );

        let resolve = [(PAGE.to_owned(), service.addr)];
        let web = WebSearch::new(String::new(), vec![url.clone()], &resolve);
        say("DuckDuckGo", shown(web.search("a fox", 1, None, 1).await));
        let searx = WebSearch::new(url.clone(), Vec::new(), &[]);
        say(
            "SearXNG",
            shown(Ok::<_, ()>(searx.engines().await.is_some())),
        );
        for scheme in ["http", "https"] {
            let page = web
                .page(&format!("{scheme}://{PAGE}:{port}/"), LIMITS)
                .await;
            say(
                &format!("A page over {scheme}"),
                shown(page.map(|page| page.to_json())),
            );
        }
    }
    if std::env::var_os("NEKTAR_WRITE_SERVICE_ERRORS").is_some() {
        std::fs::write(KEPT, &now).unwrap();
    }
    let kept = std::fs::read_to_string(KEPT).unwrap();
    for (n, (now, kept)) in now.lines().zip(kept.lines()).enumerate() {
        assert_eq!(now, kept, "line {}", n + 1);
    }
    assert_eq!(now.len(), kept.len());
}

fn toolkit(url: &str) -> Toolkit {
    Toolkit::new(
        runpod::client::client().unwrap(),
        url.to_owned(),
        "a password".to_owned(),
    )
}

fn shown<T: std::fmt::Debug, E: std::fmt::Debug>(answer: Result<T, E>) -> String {
    format!("{answer:?}")
}
