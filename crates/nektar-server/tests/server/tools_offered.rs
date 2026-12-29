//! What a turn offers the model, for each combination of what an answer can have: its tools as
//! they are described, in their order; what they add to the system message; how many rounds of
//! calls the answer has; and which tools answer a call though they aren't offered. The runner's
//! cache of the prompt rests on the first two, so each must stay the same to the byte
//! (`tools_offered.txt`; written anew with `NEKTAR_WRITE_TOOLS=1`, which only a change to what
//! the model is told calls for).

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU32, Ordering};

use super::*;

const KEPT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/server/tools_offered.txt"
);

/// Every tool there is, in the order the model is told of them.
const EVERY: [&str; 24] = [
    "search",
    "open",
    "show_map",
    "use_skill",
    "read_skill_file",
    "find_documents",
    "read_document",
    "propose_document",
    "generate_image",
    "find_loras",
    "comfy_nodes",
    "run",
    "clone_repo",
    "install_packages",
    "download_file",
    "view_image",
    "train_loras",
    "training_status",
    "stop_training",
    "training_samples",
    "save_lora",
    "save_memory",
    "read_memory",
    "forget_memory",
];

const WORKFLOW: &str = "a skill with a workflow";
const BY_HAND: &str = "a skill for documents only the user chooses";

/// The skills that add rounds of their own. Those are counted with these and without a skill, and
/// not with every other: that takes a while.
const COUNTED: [&str; 2] = [WORKFLOW, BY_HAND];

/// How many of the servers go on at once.
const THREADS: usize = 4;

/// A model that reads pictures, and one that doesn't.
const MODELS: [(&str, &str); 2] = [("sees", "qwen3.6-hauhau:35b-a3b"), ("", "qwen3:0.6b")];

/// Limits small enough for a test to use up an answer's rounds, and more than the fewest an
/// answer has.
fn limits() -> Value {
    json!({
        "webRounds": 4, "maps": 1, "mapPlaces": 7, "imageResults": 9,
        "codeRuns": 1, "clones": 1, "installs": 1, "downloads": 1, "codeViews": 2,
        "imageRuns": 1, "documentReads": 1, "documentProposals": 1,
        "memorySaves": 1, "memoryReads": 1, "advancedTools": true,
    })
}

/// What one of the servers has besides itself, and what its turns do.
#[derive(Clone, Copy)]
struct Has {
    searx: bool,
    comfy: bool,
    code: bool,
    /// documents, memories, and RunPod to train on
    more: bool,
    /// web search is on in its turns
    web: bool,
}

/// The texts seen, each once, by the name it is given the first time.
#[derive(Default)]
struct Seen {
    texts: Vec<(String, String)>,
}

impl Seen {
    /// What `text`, of the kind `of`, is called: the kind and its number.
    fn name(&mut self, of: &str, text: &str) -> String {
        if let Some((name, _)) = self.texts.iter().find(|(_, seen)| seen == text) {
            return name.clone();
        }
        let of = format!("{of}#");
        let before = self.texts.iter().filter(|(name, _)| name.starts_with(&of));
        let name = format!("{of}{}", before.count() + 1);
        self.texts.push((name.clone(), text.to_owned()));
        name
    }
}

/// One turn's: what it was, and what was sent and came of it.
struct Turn {
    what: String,
    system: String,
    tools: Vec<Value>,
    /// the tools that said there is no such tool
    refused: BTreeSet<String>,
    /// how many rounds of calls it had, where they were used up
    rounds: Option<usize>,
}

async fn set(nektar: &Nektar, settings: Value) {
    let saved = call(nektar, "PUT", "/store/settings", Some(settings), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
}

/// A server that has all of `has`, and the stand-ins to keep while it is asked.
async fn started(dir: &Path, has: Has) -> (Nektar, Vec<Box<dyn std::any::Any>>) {
    let runpod = FakeRunPod::start(0).await.unwrap();
    let runpod_url = Some(runpod.url());
    let mut others: Vec<Box<dyn std::any::Any>> = vec![Box::new(runpod)];
    let mut searx = None;
    if has.searx {
        let (url, served, _searches) = fake_searx().await;
        searx = Some(url);
        others.push(Box::new(served));
    }
    let mut config = None;
    if has.comfy {
        let comfy = FakeComfy::start().await;
        let text = format!("[llama_server]\ncomfyui = \"{}\"\n", comfy.url());
        config = Some(&*Box::leak(text.into_boxed_str()));
        others.push(Box::new(comfy));
    }
    let nektar = nektar_with(Options {
        searx,
        config_file: config,
        podman: has.code.then(|| fake_podman(dir)),
        runpod_url,
        ..Options::default()
    })
    .await;
    if has.code {
        fs::write(dir.join("podman/image"), "").unwrap();
    }
    nektar.flm.set_delay(Duration::ZERO);
    (nektar, others)
}

/// The skills a turn may have: what each is, as it is saved, and whether the user chose it.
async fn skills(nektar: &Nektar) -> Vec<(&'static str, Option<Value>, bool)> {
    let notes = upload_file(nektar, "text/plain", b"blurry").await;
    let workflow = small_workflow().to_string();
    let workflow = upload_file(nektar, "application/json", workflow.as_bytes()).await;
    let skill = |name: &str, more: Value| {
        with(
            json!({"name": name, "description": format!("for {name}"), "text": "Do it.",
                   "updated": 1}),
            more,
        )
    };
    let files = json!({"files": [{"name": "notes.txt", "hash": notes, "mime": "text/plain",
                                  "description": "The notes."}]});
    let graph = json!({"files": [{"name": "portrait.json", "hash": workflow,
                                  "mime": "application/json", "description": "A portrait."}]});
    let describes = json!({"document_type": "recipe"});
    let by_hand = json!({"document_type": "recipe", "manual": true});
    vec![
        ("", None, false),
        ("a skill with a file", Some(skill("Notes", files)), false),
        (WORKFLOW, Some(skill("Portraits", graph)), false),
        (
            "a skill for documents",
            Some(skill("Recipes", describes)),
            false,
        ),
        (BY_HAND, Some(skill("Recipes", by_hand.clone())), false),
        (
            "a skill for documents the user chose",
            Some(skill("Recipes", by_hand)),
            true,
        ),
    ]
}

/// The turns of one server: each skill's, with each model.
async fn turns(has: Has) -> Vec<Turn> {
    let dir = tempfile::tempdir().unwrap();
    let (nektar, _others) = started(dir.path(), has).await;
    let mut all = Vec::new();
    set(&nektar, with(limits(), json!({"memories": has.more}))).await;
    if has.more {
        let recipe = json!({"document_type": "recipe", "topic": "Quiche", "updated": 1,
                            "document": {"serves": 4}});
        save_document(&nektar, "quiche", recipe).await;
        let look = json!({"document_type": "look", "topic": "Noir", "updated": 1,
                          "document": {"light": "low"}});
        save_document(&nektar, "noir", look).await;
        let rents = json!({"template": RUNPOD_TEMPLATE, "key": RUNPOD_KEY});
        let saved = call(&nektar, "POST", "/runpod/settings", Some(rents), &CHANGE).await;
        assert_eq!(saved.status, 200, "{}", saved.text());
    }
    for (skill, saved, chosen) in skills(&nektar).await {
        if let Some(saved) = saved {
            save_skill(&nektar, "s", saved).await;
        }
        for (sees, model) in MODELS {
            let had = [
                (has.searx, "SearXNG"),
                (has.comfy, "ComfyUI"),
                (has.code, "code"),
                (has.more, "documents, memories, RunPod"),
                (has.web, "web"),
                (!sees.is_empty(), sees),
                (!skill.is_empty(), skill),
            ];
            let had: Vec<&str> = had.iter().filter(|h| h.0).map(|h| h.1).collect();
            let id = format!("t{}", all.len());
            let settings = json!({"model": model, "web": has.web});
            let asked = question(&format!("{id}-q"), None, "Go.");
            let mut start = turn_request(&id, asked, &id, settings);
            if chosen {
                start["skill"] = json!("s");
            }
            let counted = skill.is_empty() || COUNTED.contains(&skill) && !sees.is_empty();
            all.push(turn(&nektar, had.join(", "), start, counted).await);
        }
    }
    all
}

/// One turn, whose model calls every tool there is, and then, when its rounds are `counted`, goes
/// on calling as long as it may.
async fn turn(nektar: &Nektar, what: String, start: Value, counted: bool) -> Turn {
    // which tools it has, before it can be told to call one of them
    let of_it = |request: &Value, asked: &str| {
        let messages = request["messages"].to_string();
        messages.contains(asked) && !messages.contains("Write a title for this conversation")
    };
    let mut asks = start.clone();
    let (chat, first) = (
        format!("{}-first", start["reply"].as_str().unwrap()),
        "Which?",
    );
    asks["conversation"]["id"] = json!(chat);
    asks["question"]["id"] = json!(format!("{chat}-q"));
    asks["question"]["content"] = json!(format!("{first} {what}."));
    asks["reply"] = json!(format!("{chat}-r"));
    nektar.flm.take_requests();
    whole_turn(nektar, asks).await;
    let requests = nektar.flm.take_requests();
    let sent = requests.iter().find(|r| of_it(r, first)).unwrap();
    let system = match &sent["messages"][0] {
        message if message["role"] == "system" => message["content"].as_str().unwrap(),
        _ => "",
    };
    let tools = sent["tools"].as_array().cloned().unwrap_or_default();
    let mut turn = Turn {
        what,
        system: system.to_owned(),
        tools,
        refused: BTreeSet::new(),
        rounds: None,
    };
    let Some(known) = turn.tools.first() else {
        return turn;
    };

    let known = known["function"]["name"].as_str().unwrap().to_owned();
    let nothing = json!({});
    let mut every = vec![(known.as_str(), nothing.clone())];
    every.extend(EVERY.map(|name| (name, nothing.clone())));
    nektar.flm.call_tools(&every);
    for _ in 0..if counted { 100 } else { 1 } {
        // a call of a tool there isn't is no idle one, so only the rounds end it
        let round = [
            (known.as_str(), nothing.clone()),
            ("nothing", nothing.clone()),
        ];
        nektar.flm.call_tools(&round);
    }
    let reply = ended_reply(&whole_turn(nektar, start).await);
    nektar.flm.forget_calls();
    turn.rounds = counted.then(|| reply["rounds"].as_array().map_or(0, Vec::len));
    let requests = nektar.flm.take_requests();
    let told = requests.iter().rev().find(|r| of_it(r, "\"Go.\"")).unwrap();
    for message in told["messages"].as_array().unwrap() {
        let said = message["content"].as_str().unwrap_or_default();
        let named = said.strip_prefix("There is no tool named ");
        if let Some((name, _)) = named.and_then(|said| said.split_once('.'))
            && message["role"] == "tool"
        {
            turn.refused.insert(name.to_owned());
        }
    }
    assert!(turn.refused.remove("nothing"), "{told}");
    turn
}

/// `text` without the date it gives the model as today's.
fn undated(text: &str) -> String {
    let Some((said, rest)) = text.split_once("Today is ") else {
        return text.to_owned();
    };
    let rest = rest.split_once(". You have").unwrap().1;
    format!("{said}Today is (the day). You have{rest}")
}

#[test]
fn every_combination_of_tools_is_offered_as_it_was() {
    let has = |n: u32| {
        let is = |bit: u32| n & (1 << bit) != 0;
        Has {
            searx: is(4),
            comfy: is(3),
            code: is(2),
            more: is(1),
            web: is(0),
        }
    };
    // a few threads: they are many turns, and more threads are in each other's way
    let next = AtomicU32::new(0);
    let taking = || {
        let mut runtime = tokio::runtime::Builder::new_current_thread();
        let runtime = runtime.enable_all().build().unwrap();
        let own = std::iter::repeat_with(|| next.fetch_add(1, Ordering::Relaxed));
        own.take_while(|n| *n < 32)
            // SearXNG is asked nothing without web search
            .filter(|n| has(*n).web || !has(*n).searx)
            .map(|n| (n, runtime.block_on(turns(has(n)))))
            .collect::<Vec<_>>()
    };
    let mut all: Vec<_> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..THREADS).map(|_| scope.spawn(taking)).collect();
        let done = threads.into_iter().map(|thread| thread.join().unwrap());
        done.flatten().collect()
    });
    all.sort_by_key(|(n, _)| *n);
    let mut seen = Seen::default();
    let mut now = String::new();
    for turn in all.into_iter().flat_map(|(_, turns)| turns) {
        let system = undated(&turn.system);
        let parts = (!system.is_empty()).then(|| system.split("\n\n"));
        let parts = parts.into_iter().flatten();
        let parts: Vec<String> = parts.map(|part| seen.name("system", part)).collect();
        let mut tools = Vec::new();
        let mut offered = BTreeSet::new();
        for tool in &turn.tools {
            let name = tool["function"]["name"].as_str().unwrap();
            tools.push(seen.name(name, &tool.to_string()));
            offered.insert(name.to_owned());
        }
        let refused = &turn.refused;
        assert!(offered.is_disjoint(refused), "{}: {refused:?}", turn.what);
        let hidden = EVERY.iter().filter(|name| {
            !turn.tools.is_empty() && !offered.contains(**name) && !refused.contains(**name)
        });
        let hidden: Vec<&str> = hidden.copied().collect();
        now.push_str(&format!(
            "== {}\nsystem: {}\ntools: {}\nanswered though not offered: {}\n",
            turn.what,
            parts.join(" "),
            tools.join(" "),
            hidden.join(" ")
        ));
        if let Some(rounds) = turn.rounds {
            now.push_str(&format!("rounds: {rounds}\n"));
        }
    }
    for (name, text) in seen.texts {
        now.push_str(&format!("-- {name}\n{text}\n"));
    }
    if std::env::var_os("NEKTAR_WRITE_TOOLS").is_some() {
        fs::write(KEPT, &now).unwrap();
    }
    let kept = fs::read_to_string(KEPT).unwrap();
    for (n, (now, kept)) in now.lines().zip(kept.lines()).enumerate() {
        assert_eq!(now, kept, "line {}", n + 1);
    }
    assert_eq!(now.len(), kept.len());
}
