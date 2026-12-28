//! What is read of steps kept in the store, in every shape one was written in: `stored.json` has
//! a reply with a step of each kind, those older versions wrote (without the fields that came
//! later) among them.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use serde_json::{Value, json};

use crate::store::Message;
use crate::turns::replay::{Telling, replayed_as};
use crate::turns::request::{InPaths, Sizes, branch_pictures};
use crate::turns::steps::{IN_BACKGROUND, ImageStep, State, Step, steps_of};

fn stored() -> Message {
    let mut reply: Value = serde_json::from_str(include_str!("stored.json")).unwrap();
    reply["id"] = json!("r");
    reply["role"] = json!("assistant");
    serde_json::from_value(reply).unwrap()
}

/// What the replay of the stored reply gives, a message to a line: to a later turn, with its round
/// ends and without; to its own turn; and once the sandbox has none of what it had.
fn told() -> String {
    let plain = stored();
    let mut rounds = plain.clone();
    let steps = plain.body["steps"].as_array().unwrap().len();
    rounds.body.insert(
        "rounds".into(),
        json!([{"reasoning": 15, "content": 13, "steps": 5},
               {"reasoning": 17, "content": 33, "steps": steps - 1}]),
    );
    let there = InPaths {
        files: HashMap::from([("d0d0d0d0".to_owned(), "map (2).png".to_owned())]),
        repos: Some(HashSet::from(["tools".to_owned(), "empty".to_owned()])),
        packages: Some(HashSet::from(["node".to_owned(), "python".to_owned()])),
    };
    let gone = InPaths {
        files: HashMap::new(),
        repos: Some(HashSet::new()),
        packages: Some(HashSet::new()),
    };
    let sizes = Sizes::from([("f0f0f0f0".to_owned(), (1280, 960))]);
    let whole = Telling::Whole { output: 3000 };
    let mut lines = Vec::new();
    for (name, m, paths, telling) in [
        ("later", &plain, &InPaths::new(), Telling::Short),
        ("later, in rounds", &rounds, &there, Telling::Short),
        ("later, all of it gone", &plain, &gone, Telling::Short),
        ("its own", &plain, &there, whole),
        ("its own, in rounds", &rounds, &there, whole),
    ] {
        let sent = replayed_as(m, "1", paths, &sizes, telling);
        lines.push(format!("# {name}"));
        lines.extend(sent.work.iter().map(Value::to_string));
        lines.push(json!([sent.answer, sent.thought]).to_string());
    }
    lines.push("# the pictures it made".to_owned());
    let made = branch_pictures(std::slice::from_ref(&plain)).into_iter();
    lines.extend(made.map(|picture| json!([picture.hash, picture.name]).to_string()));
    lines.join("\n") + "\n"
}

/// `replayed.txt` was written by the code that read the steps by key: what the model is sent of
/// an earlier reply must stay the same to the byte, for the runner's prompt cache. When what it is
/// told is meant to change, write it again with
/// `NEKTAR_WRITE_REPLAYED=1 cargo test -p nektar-server stored_tests`.
#[test]
fn stored_steps_are_told_to_the_model_as_they_always_were() {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/turns/steps/replayed.txt");
    let now = told();
    if std::env::var_os("NEKTAR_WRITE_REPLAYED").is_some() {
        std::fs::write(&file, &now).unwrap();
        return;
    }
    let written = std::fs::read_to_string(&file).unwrap();
    let differs = now.lines().zip(written.lines()).find(|(a, b)| a != b);
    assert!(now == written, "the first line to differ: {differs:#?}");
}

/// What is written of a stored step, once read, is what was stored, besides the defaults of fields
/// that its version didn't write; read once more and written again, it is the same to the byte.
#[test]
fn a_stored_step_read_and_written_is_the_same_step() {
    let reply = stored();
    let mut kinds = HashSet::new();
    for kept in reply.body["steps"].as_array().unwrap() {
        let step = Step::read(kept);
        assert!(!matches!(step, Step::Unknown(_)), "{kept}");
        kinds.insert(kept["kind"].as_str().unwrap());
        let written = json!(step);
        for (field, value) in kept.as_object().unwrap() {
            assert_eq!(written.get(field), Some(value), "{field} of {kept}");
        }
        assert_eq!(Step::read(&written), step);
        assert_eq!(json!(Step::read(&written)).to_string(), written.to_string());
    }
    // one of each kind there is
    let mut every: Vec<&str> = kinds.into_iter().collect();
    every.sort_unstable();
    assert_eq!(
        every,
        [
            "clone",
            "compact",
            "document",
            "download",
            "image",
            "imagesearch",
            "install",
            "map",
            "memory",
            "open",
            "proposal",
            "read",
            "run",
            "search",
            "training",
            "unread",
            "view",
        ]
    );
}

#[test]
fn a_step_of_a_kind_not_known_is_kept_as_it_is_and_told_to_no_one() {
    let dream = json!({"kind": "dream", "of": ["sheep"], "state": "run", "hash": "a".repeat(64)});
    for kept in [
        dream.clone(),
        json!({"state": "ok"}),
        json!("odd"),
        json!({"kind": 3}),
    ] {
        let step = Step::read(&kept);
        assert_eq!(step, Step::Unknown(kept.clone()));
        assert_eq!(json!(step), kept);
        assert!(!step.is_from_outside() && step.pictures_kept().is_empty());
    }
    let mut reply = stored();
    reply.content = "Done.".to_owned();
    reply.body.insert("steps".into(), json!([dream]));
    let sent = replayed_as(&reply, "1", &InPaths::new(), &Sizes::new(), Telling::Short);
    assert!(sent.work.is_empty(), "{:?}", sent.work);
    // it still stops with the turn that made it
    let mut kept = dream.clone();
    let stop = |step: &mut Step| {
        step.set_state(State::Stopped);
        true
    };
    assert!(Step::read(&kept).goes_on() && Step::change(&mut kept, stop));
    let mut stopped = dream;
    stopped["state"] = json!("stopped");
    assert_eq!(kept, stopped);
}

/// A step of a kind that is known stays one, whatever is wrong with its fields: whether a chat
/// read something from outside goes by it.
#[test]
fn a_field_that_cant_be_read_is_its_default_and_the_rest_is_read() {
    let kept = json!({"kind": "search", "q": 7, "state": "odd", "results": [1, 2],
        "err": "no answer", "later": true});
    let Step::Web(step) = Step::read(&kept) else {
        panic!("{:?}", Step::read(&kept));
    };
    assert_eq!((step.q.as_str(), step.state), ("", State::Unknown));
    assert_eq!(
        (step.results, step.err.as_deref()),
        (vec![1, 2], Some("no answer"))
    );
    assert!(Step::read(&kept).is_from_outside());
    let map = json!({"kind": "map", "places": [{"asked": "Here"},
        {"asked": "Kalmar", "name": "Kalmar", "lat": 56, "lon": 16.3, "picture": "c".repeat(64)}]});
    assert_eq!(Step::read(&map).pictures_kept(), ["c".repeat(64)]);
}

#[test]
fn a_change_to_a_step_leaves_what_it_doesnt_know() {
    let mut kept = json!({"later": 1, "kind": "image", "state": "running", "slots": 3,
        "background": true, "node": "KSampler", "progress": [1, 8]});
    let unchanged = kept.clone();
    assert!(!Step::change(&mut kept, |_| false));
    assert_eq!(kept, unchanged);
    assert!(Step::change(&mut kept, |step| match step {
        Step::Image(step) => step.fail_in_background("Gone."),
        _ => false,
    }));
    assert_eq!(
        kept,
        json!({"later": 1, "kind": "image", "state": "err", "slots": 3, "background": true,
               "err": "Gone."})
    );
}

/// The store finds the messages with pictures made in the background by a part of their JSON.
#[test]
fn a_step_in_the_background_is_found_by_its_json() {
    let mut step = ImageStep::asked("Portraits", "portrait.json", serde_json::Map::new());
    step.background = Some(true);
    let step = Step::Image(step);
    assert!(step.is_background());
    assert!(json!(step).to_string().contains(IN_BACKGROUND));
}

/// What the store and the memories go by: the pictures the steps keep, and the kinds of step that
/// read something from outside.
#[test]
fn the_steps_say_what_they_keep_and_what_came_from_outside() {
    let steps = steps_of(&stored().body);
    let mut kept: Vec<&str> = steps.iter().flat_map(Step::pictures_kept).collect();
    kept.retain(|hash| hash.len() == 64);
    let hashes = [
        "ca".repeat(32),
        "a1b2c3d4".repeat(8),
        "b1b2c3d4".repeat(8),
        "be".repeat(32),
    ];
    assert_eq!(kept.iter().collect::<HashSet<_>>().len(), hashes.len());
    for hash in &hashes {
        assert!(kept.contains(&hash.as_str()), "{hash}");
    }
    let outside: HashSet<String> = steps
        .iter()
        .filter(|step| step.is_from_outside())
        .map(|step| json!(step)["kind"].as_str().unwrap().to_owned())
        .collect();
    let kinds = [
        "search",
        "imagesearch",
        "open",
        "clone",
        "install",
        "download",
    ];
    assert_eq!(outside, kinds.map(str::to_owned).into());
}
