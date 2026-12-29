//! What the page is sent of a download, of FLM's models and of Hugging Face's, in each way one
//! can end; and why one was refused. The page reads the snapshots by their fields and shows the
//! messages as they are, so each must stay the same to the byte (`download_snapshots.txt`;
//! written anew with `NEKTAR_WRITE_DOWNLOADS=1`, which only a change to what a download says
//! calls for).

use super::*;

const KEPT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/server/download_snapshots.txt"
);

const FLM: &str = "/flm/pull";
const HF: &str = "/llama/pull";

/// What was seen, as the kept file has it.
#[derive(Default)]
struct Seen(String);

impl Seen {
    /// Adds what `method` at `path` answers, under `title`, and gives it back.
    async fn ask(
        &mut self,
        nektar: &Nektar,
        title: &str,
        (method, path): (&str, &str),
        body: Option<Value>,
    ) -> Reply {
        let reply = call(nektar, method, path, body, &PAGE).await;
        self.add(nektar, title, &format!("{} {}", reply.status, reply.text()));
        reply
    }

    fn add(&mut self, nektar: &Nektar, title: &str, text: &str) {
        let text = steady(nektar, text);
        self.0
            .push_str(&format!("## {title}\n{}\n\n", text.trim_end()));
    }

    /// Follows download `job` of the kind at `path` to its end, and adds how it ended: its last
    /// event as the stream sends it, and the snapshot kept, by itself and in the list of models.
    async fn end(&mut self, nektar: &Nektar, title: &str, path: &str, job: &Value) {
        let this = format!("{path}?id={}", job["id"].as_str().unwrap());
        let whole = call(nektar, "GET", &this, None, &PAGE).await;
        assert_eq!(whole.status, 200, "{}", whole.text());
        // followed again once it has ended, it is one event
        let last = self.ask(nektar, title, ("GET", &this), None).await;
        assert_eq!(sse_events(&whole).last(), sse_events(&last).last());
        let kept = call(nektar, "GET", path, None, &PAGE).await.text();
        assert_eq!(last.text(), format!("data: {kept}\n\n"));
        let list = path.replace("/pull", "/models");
        let list = call(nektar, "GET", &list, None, &PAGE).await.text();
        assert!(list.contains(&format!("\"pull\":{kept}")), "{list}");
    }
}

/// `text` without what differs from run to run: the test's folder, the stand-in command's, a
/// download's id, and how far one got that was stopped.
fn steady(nektar: &Nektar, text: &str) -> String {
    let text = text
        .replace(&nektar.dir.path().display().to_string(), "DIR")
        .replace(&fake_flm_cli().display().to_string(), "fake-flm-cli");
    let mut out = String::new();
    let mut rest = text.as_str();
    let stopped = text.contains("\"cancel");
    while let Some(at) = rest.find("\":") {
        let (before, after) = rest.split_at(at + 2);
        out.push_str(before);
        let value = after.find([',', '}']).unwrap_or(after.len());
        rest = if before.ends_with("\"id\":") {
            out.push_str("ID");
            &after[value..]
        } else if stopped && before.contains("\"bytes_") {
            out.push_str("BYTES");
            &after[value..]
        } else {
            after
        };
    }
    out + rest
}

fn flm_model() -> Option<Value> {
    Some(json!({"model": PULL_MODEL}))
}

/// Downloads of both kinds that are stopped, and what else is refused meanwhile.
async fn stopped(seen: &mut Seen, hf: &FakeHf) {
    let nektar = nektar_with(Options {
        flm_cli: true,
        hf_url: Some(hf.url()),
        ..Options::default()
    })
    .await;
    hf.pace(20_000);
    let tiny = || Some(nektar.tiny_pull("tiny"));
    for (path, asked, other, others) in [
        (FLM, flm_model(), HF, tiny()),
        (HF, tiny(), FLM, flm_model()),
    ] {
        seen.ask(
            &nektar,
            &format!("{path}: none yet, or the other's"),
            ("GET", path),
            None,
        )
        .await;
        let started = seen
            .ask(
                &nektar,
                &format!("{path}: started"),
                ("POST", path),
                asked.clone(),
            )
            .await;
        let job = started.json();
        let title = format!("{path}: started again while it goes");
        seen.ask(&nektar, &title, ("POST", path), asked).await;
        let title = format!("{other}: started while {path} goes");
        seen.ask(&nektar, &title, ("POST", other), others).await;
        // the file Hugging Face's is at is named once that has begun
        until("a file is named", async || {
            let now = call(&nektar, "GET", path, None, &PAGE).await.json();
            path == FLM || now["file"].is_string()
        })
        .await;
        let this = format!("{path}?id={}", job["id"].as_str().unwrap());
        seen.ask(
            &nektar,
            &format!("{path}: stopped"),
            ("DELETE", &this),
            None,
        )
        .await;
        seen.end(&nektar, &format!("{path}: once stopped"), path, &job)
            .await;
        seen.ask(
            &nektar,
            &format!("{path}: stopped again once it has ended"),
            ("DELETE", &this),
            None,
        )
        .await;
        for method in ["GET", "DELETE"] {
            let title = format!("{path}: {method} of one that isn't there");
            seen.ask(&nektar, &title, (method, &format!("{path}?id=x")), None)
                .await;
        }
    }
}

/// Asks `done` again until it says so.
async fn until(what: &str, done: impl AsyncFn() -> bool) {
    for _ in 0..500 {
        if done().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never: {what}");
}

/// What a removal of one of FLM's models keeps from starting, and what keeps it from starting.
async fn removing(seen: &mut Seen, hf: &FakeHf) {
    let nektar = nektar_with(Options {
        flm_cli: true,
        hf_url: Some(hf.url()),
        ..Options::default()
    })
    .await;
    let remove = || Some(json!({"model": REMOVE_MODEL}));
    let job = nektar.start_pull().await;
    let title = "/flm/remove: while /flm/pull goes";
    seen.ask(&nektar, title, ("POST", "/flm/remove"), remove())
        .await;
    let this = format!("{FLM}?id={}", job["id"].as_str().unwrap());
    call(&nektar, "DELETE", &this, None, &PAGE).await;
    nektar.follow_pull(&job).await;

    nektar.edit_catalog(|models| models["qwen3"]["0.6b"]["fake_remove_seconds"] = json!(2));
    let removal = nektar.remove(remove().unwrap());
    let meanwhile = async {
        until("the removal has begun", async || {
            let pull = call(&nektar, "POST", FLM, Some(json!({"model": "no:1b"})), &PAGE).await;
            pull.text().contains("removal")
        })
        .await;
        let title = format!("{FLM}: while a model is removed");
        seen.ask(&nektar, &title, ("POST", FLM), flm_model()).await;
        let title = "/flm/remove: while a model is removed";
        seen.ask(&nektar, title, ("POST", "/flm/remove"), remove())
            .await;
        // a removal takes none of the files of llama.cpp's models: their download goes on
        let title = format!("{HF}: while one of FLM's models is removed");
        let tiny = Some(nektar.tiny_pull("tiny"));
        seen.ask(&nektar, &title, ("POST", HF), tiny).await;
    };
    let (removed, ()) = tokio::join!(removal, meanwhile);
    assert_eq!(removed.status, 200, "{}", removed.text());
}

/// How a download of one of FLM's models ends, by what the stand-in is told of the model.
async fn flm(seen: &mut Seen) {
    for (title, told) in [
        ("done", json!({})),
        (
            "a file that doesn't match",
            json!({"fake_pull_failure": true}),
        ),
        ("not ready after all", json!({"fake_pull_unready": true})),
        ("for a newer FLM", json!({"fake_config_version": "1.0.15"})),
        (
            "not to be confirmed",
            json!({"fake_inventory_unavailable": true}),
        ),
    ] {
        let nektar = nektar_with_cli().await;
        nektar.edit_catalog(|models| {
            let target = &mut models["qwen3.6-oga-hipep"]["27b"];
            // one file, but for the one that stops after its first
            if told["fake_pull_unready"].is_null() {
                target["files"] = json!(["config.json"]);
            }
            *target = with(target.clone(), told);
        });
        fs::remove_file(nektar.models_dir().join("Qwen3.6-27B_gpuep/config.json")).unwrap();
        let job = nektar.start_pull().await;
        seen.end(&nektar, &format!("{FLM}: {title}"), FLM, &job)
            .await;
    }
    let nektar = nektar_with_cli().await;
    for (title, model) in [
        ("one that is installed", "qwen3:0.6b"),
        ("one that isn't in the catalog", "nothing:1b"),
    ] {
        let asked = Some(json!({"model": model}));
        seen.ask(&nektar, &format!("{FLM}: {title}"), ("POST", FLM), asked)
            .await;
    }
}

/// How a download from Hugging Face ends.
async fn hugging_face(seen: &mut Seen, hf: &FakeHf) {
    let nektar = nektar_with_hf(hf).await;
    let title = format!("{HF}: done");
    let started = call(&nektar, "POST", HF, Some(nektar.tiny_pull("tiny")), &PAGE).await;
    seen.end(&nektar, &title, HF, &started.json()).await;
    let title = format!("{HF}: an id that is taken");
    let taken = Some(nektar.tiny_pull("tiny"));
    seen.ask(&nektar, &title, ("POST", HF), taken).await;
    for (title, field, value) in [
        ("no file", "model", json!([])),
        ("a file that isn't there", "model", json!(["nope.gguf"])),
        ("no repository", "repo", json!("tiny")),
        (
            "a repository that isn't there",
            "repo",
            json!("someone/nothing"),
        ),
        ("no commit", "revision", json!("main")),
    ] {
        let mut asked = nektar.tiny_pull("other");
        asked[field] = value;
        seen.ask(
            &nektar,
            &format!("{HF}: {title}"),
            ("POST", HF),
            Some(asked),
        )
        .await;
    }
    hf.corrupt("unsloth/tiny-GGUF/mmproj-BF16.gguf");
    let title = format!("{HF}: a file that doesn't match");
    let started = call(&nektar, "POST", HF, Some(nektar.tiny_pull("other")), &PAGE).await;
    seen.end(&nektar, &title, HF, &started.json()).await;
}

#[tokio::test]
async fn a_download_s_snapshots_say_what_they_did_however_it_ends() {
    let root = tempfile::tempdir().unwrap();
    hf_repo(root.path());
    let mut seen = Seen::default();
    let hf = FakeHf::start(0, root.path().to_owned()).await.unwrap();
    stopped(&mut seen, &hf).await;
    removing(&mut seen, &hf).await;
    flm(&mut seen).await;
    let hf = FakeHf::start(0, root.path().to_owned()).await.unwrap();
    hugging_face(&mut seen, &hf).await;
    let now = seen.0;
    if std::env::var_os("NEKTAR_WRITE_DOWNLOADS").is_some() {
        fs::write(KEPT, &now).unwrap();
    }
    let kept = fs::read_to_string(KEPT).unwrap();
    for (n, (now, kept)) in now.lines().zip(kept.lines()).enumerate() {
        assert_eq!(now, kept, "line {}", n + 1);
    }
    assert_eq!(now.len(), kept.len());
}
