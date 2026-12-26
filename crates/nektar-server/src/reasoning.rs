//! How much a model reasons: the levels a chat may choose (`Effort`), and which of them each
//! model really has (`ReasoningCaps`), worked out per runner.
//!
//! - FastFlowLM takes `reasoning_effort`, but for most families a level only turns thinking on;
//!   gpt-oss, Hy-Memory and Inkling-2 have levels of their own (`flm_caps`). FLM keeps the last
//!   level it was sent, so a turn always sends one.
//! - llama.cpp works the levels out from each model's chat template when it loads, and says them
//!   in `/props` (`chat_template_caps.reasoning_effort_levels`). The level used when none is
//!   sent isn't said, so it is found by rendering a prompt with each level through
//!   `/apply-template` (`probe_llama`). Both answer only for a loaded model: until a model has
//!   loaded once, its GGUF header says only whether it thinks, and its levels are Nektar's
//!   thinking budgets. What was found is kept in the data folder (`reasoning-caps.json`), by
//!   the model file's size and time, and found again at each server's first load of it.
//! - A remote API doesn't say which models reason: they are offered the common levels.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use axum::http::StatusCode;
use parking_lot::Mutex;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use ts_rs::TS;

use crate::App;
use crate::llama_models::Role;
use crate::runner::Runner;
use crate::upstream::Upstream;

/// How much a chat's model reasons: a level, `none` for not at all, or `default`, the model's
/// own choice. The names are llama.cpp's, OpenAI's and Gemini's.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, TS,
)]
#[serde(rename_all = "lowercase")]
#[ts(rename = "Reasoning")]
pub enum Effort {
    #[default]
    Default,
    None,
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

impl Effort {
    /// The effort a name stands for: llama.cpp's, OpenAI's, or `off`.
    pub fn named(name: &str) -> Option<Effort> {
        Some(match name {
            "default" => Effort::Default,
            "none" | "off" => Effort::None,
            "minimal" => Effort::Minimal,
            "low" => Effort::Low,
            "medium" => Effort::Medium,
            "high" => Effort::High,
            "xhigh" => Effort::Xhigh,
            "max" => Effort::Max,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Effort::Default => "default",
            Effort::None => "none",
            Effort::Minimal => "minimal",
            Effort::Low => "low",
            Effort::Medium => "medium",
            Effort::High => "high",
            Effort::Xhigh => "xhigh",
            Effort::Max => "max",
        }
    }

    /// A level, not `default` or `none`.
    pub fn is_level(self) -> bool {
        !matches!(self, Effort::Default | Effort::None)
    }
}

/// The level a conversation's turn asks for: its own (`chosen`), else the default for new chats
/// in Settings (`reasoning`). Settings from before there were levels have only the on/off
/// `reason`: on is the model's default, off is `none`.
pub fn chat_level(chosen: Option<Effort>, settings: &Map<String, Value>) -> Effort {
    chosen
        .or_else(|| settings.get("reasoning")?.as_str().and_then(Effort::named))
        .unwrap_or(match settings.get("reason") {
            Some(Value::Bool(false)) => Effort::None,
            _ => Effort::Default,
        })
}

/// What a model can do about reasoning.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(rename = "ReasoningKind")]
pub enum Kind {
    /// it doesn't reason
    None,
    /// it always reasons, and has no levels
    Always,
    /// it reasons at levels, or only on and off when it has none
    Levels,
    /// its runner doesn't say
    Unknown,
}

/// Where a model's levels come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(rename = "ReasoningVia")]
pub enum Via {
    /// the model's own: its template or its runner's model code has them
    Native,
    /// Nektar's thinking budgets, on a model that thinks only on or off (llama.cpp)
    Budget,
}

/// What a model can do about reasoning, for the chat's picker and the turn's clamp.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(rename = "ReasoningCaps", optional_fields)]
pub struct Caps {
    pub kind: Kind,
    /// the levels to offer, lowest first, without `none` and `default`; none for a model that
    /// only thinks or doesn't
    pub levels: Vec<Effort>,
    /// thinking can be turned off
    pub off: bool,
    /// what `default` turns out to be, where known: a level, or `none`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Effort>,
    pub via: Via,
    /// its runner can cap the thinking (llama.cpp)
    pub budgets: bool,
}

impl Caps {
    fn of(kind: Kind) -> Self {
        Caps {
            kind,
            levels: Vec::new(),
            off: false,
            default: None,
            via: Via::Native,
            budgets: false,
        }
    }

    /// A model that doesn't reason.
    pub fn none() -> Self {
        Caps::of(Kind::None)
    }

    /// A remote API's model: the common levels, and the API's own default.
    pub fn remote() -> Self {
        Caps::remote_without(std::iter::empty())
    }

    /// A remote API's model that refused the levels `refused`: the common levels but those. One
    /// that refused them all, and none, doesn't reason as far as Nektar can tell.
    pub fn remote_without(refused: impl IntoIterator<Item = Effort>) -> Self {
        let refused: Vec<Effort> = refused.into_iter().collect();
        let levels: Vec<Effort> = [Effort::Low, Effort::Medium, Effort::High]
            .into_iter()
            .filter(|level| !refused.contains(level))
            .collect();
        let off = !refused.contains(&Effort::None);
        if levels.is_empty() && !off {
            return Caps::none();
        }
        Caps {
            levels,
            off,
            ..Caps::of(Kind::Unknown)
        }
    }
}

/// An FLM model's caps, from its catalog entry's `details`: its `family`, and whether it
/// thinks (`think`) and can be told not to (`think_toggleable`).
pub fn flm_caps(details: &Value) -> Caps {
    let think = details["think"] == true;
    let toggles = details["think_toggleable"] == true;
    let levels = |levels: &[Effort], off: bool, default: Effort| Caps {
        levels: levels.to_vec(),
        off,
        default: Some(default),
        ..Caps::of(Kind::Levels)
    };
    use Effort::{High, Low, Max, Medium, Minimal, None, Xhigh};
    // FLM's model code for these reads the level (FastFlowLM v1.0.14): gpt-oss puts it in its
    // Harmony system prompt and refuses none; Hy-Memory has low and high, and high for medium;
    // Inkling-2's template takes all of them
    match details["family"].as_str() {
        Some("gpt-oss") => levels(&[Low, Medium, High], false, Low),
        Some("hy-memory") => levels(&[Low, High], true, None),
        Some("inkling-2") => levels(&[Minimal, Low, Medium, High, Xhigh, Max], true, High),
        // any level only turns thinking on
        _ if toggles => levels(&[], true, if think { High } else { None }),
        _ if think => Caps::of(Kind::Always),
        _ => Caps::none(),
    }
}

/// The levels Nektar's thinking budgets give a llama.cpp model that thinks only on or off.
const BUDGET_LEVELS: [Effort; 3] = [Effort::Low, Effort::Medium, Effort::High];

/// A llama.cpp model's caps before it has loaded: its GGUF header says whether its template
/// turns thinking on and off (`thinks`), and Nektar's budgets are its levels.
pub fn llama_header_caps(thinks: bool) -> Caps {
    if !thinks {
        return Caps::none();
    }
    Caps {
        kind: Kind::Levels,
        levels: BUDGET_LEVELS.to_vec(),
        off: true,
        default: None,
        via: Via::Budget,
        budgets: true,
    }
}

/// A llama.cpp model's caps, from `/props`' `chat_template_caps` and the level its template
/// uses when sent none (`default`, as `probe_llama` finds it). `thinks`: its template turns
/// thinking on and off, as its GGUF header says, which `none` does.
pub fn llama_caps(template_caps: &Value, thinks: bool, default: Option<Effort>) -> Caps {
    let mut levels: Vec<Effort> = template_caps["reasoning_effort_levels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|level| level.as_str().and_then(Effort::named))
        .filter(|level| level.is_level())
        .collect();
    levels.sort();
    levels.dedup();
    if levels.is_empty() {
        return llama_header_caps(thinks);
    }
    Caps {
        kind: Kind::Levels,
        levels,
        off: thinks,
        default,
        via: Via::Native,
        budgets: true,
    }
}

/// Which of `levels` a prompt rendered with no level (`plain`) matches, each rendered as
/// `renders` has them: that one is the template's default.
pub fn default_of(plain: &str, renders: &[(Effort, String)]) -> Option<Effort> {
    renders
        .iter()
        .find(|(_, rendered)| rendered == plain)
        .map(|(level, _)| *level)
}

/// How long `/props` and `/apply-template` may take.
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// A loaded llama.cpp model's caps, asked of the router: its levels, whether it turns thinking
/// off (its template renders a question apart with thinking off and on), and its default, found
/// by rendering a question with no level and with each of them. None when the router doesn't
/// answer, as for a model that isn't loaded.
pub async fn probe_llama(llama: &Upstream, model: &str, thinks: bool) -> Option<Caps> {
    let path = format!(
        "/props?model={}",
        utf8_percent_encode(model, NON_ALPHANUMERIC)
    );
    let (status, props) = llama.get_json(&path, PROBE_TIMEOUT, None).await.ok()?;
    if status != StatusCode::OK {
        return None;
    }
    let render = async |level: Option<Effort>, thinking: Option<bool>| {
        let mut body = json!({"model": model, "messages": [{"role": "user", "content": "Hi"}]});
        if let Some(level) = level {
            body["reasoning_effort"] = json!(level.name());
        }
        if let Some(thinking) = thinking {
            body["chat_template_kwargs"] = json!({"enable_thinking": thinking});
        }
        match llama
            .post_json("/apply-template", &body, PROBE_TIMEOUT, None)
            .await
        {
            Ok((StatusCode::OK, answer)) => answer["prompt"].as_str().map(str::to_owned),
            _ => None,
        }
    };
    // a template that renders thinking off apart from on turns it off, whatever the header says
    let toggles = match (
        render(None, Some(false)).await,
        render(None, Some(true)).await,
    ) {
        (Some(off), Some(on)) => off != on,
        _ => false,
    };
    let caps = llama_caps(&props["chat_template_caps"], thinks || toggles, None);
    if caps.via != Via::Native {
        return Some(caps);
    }
    let Some(plain) = render(None, None).await else {
        return Some(caps);
    };
    let mut renders = Vec::new();
    for &level in &caps.levels {
        if let Some(rendered) = render(Some(level), None).await {
            renders.push((level, rendered));
        }
    }
    let default = default_of(&plain, &renders);
    Some(Caps { default, ..caps })
}

/// A llama.cpp model's caps: as the router says them once it has loaded it (`loaded`), asked
/// once per server; else as found before, or as its GGUF header says.
pub async fn llama_caps_of(app: &App, model: &str, loaded: bool) -> Caps {
    let registered = app.llama_models.get(model);
    let thinks = registered.as_ref().is_some_and(|r| r.facts.thinks);
    let file = registered
        .as_ref()
        .and_then(|r| r.file(Role::Model))
        .map(|f| file_key(&f.path))
        .unwrap_or_default();
    if loaded
        && !app.llama_caps.is_fresh(model)
        && let Some(llama) = app.runners.llama()
        && let Some(caps) = probe_llama(llama, model, thinks).await
    {
        app.llama_caps.keep(model, &file, caps.clone());
        return caps;
    }
    app.llama_caps
        .get(model, &file)
        .unwrap_or_else(|| llama_header_caps(thinks))
}

/// A model's caps, by its runner; a llama.cpp model's as the router says them once it has
/// loaded it (`loaded`).
pub async fn caps_of(app: &App, runner: Runner, model: &str, loaded: bool) -> Caps {
    match runner {
        Runner::Flm => {
            let entries = app.catalog.entries();
            flm_caps(entries.get(model).map_or(&Value::Null, |e| &e["details"]))
        }
        Runner::Llama => llama_caps_of(app, model, loaded).await,
        Runner::Remote => app
            .runners
            .remote()
            .map_or_else(Caps::remote, |remote| remote.caps(model)),
    }
}

/// Puts each of `/v1/models`' models' reasoning caps on it (`reasoning`), by its runner.
pub async fn add_caps(app: &App, models: &mut [Value]) {
    for model in models {
        let id = model["id"].as_str().unwrap_or_default().to_owned();
        let runner = match model["runner"].as_str() {
            Some("flm") => Runner::Flm,
            Some("llama.cpp") => Runner::Llama,
            Some("remote") => Runner::Remote,
            _ => continue,
        };
        let caps = caps_of(app, runner, &id, model["loaded"] == true).await;
        model["reasoning"] = json!(caps);
    }
}

/// The level a model reasons at when `asked` for one, as its `caps` allow:
/// - a level it hasn't: the nearest it has below, else its lowest
/// - `none` on a model that can't stop thinking: its lowest level, else its default
/// - any on a model that has no levels or doesn't reason: its default, as nothing is sent
/// - on a model that thinks only on and off, a level stays: any of them turns it on
/// - a remote API's model: as asked, as the API decides
pub fn clamp(asked: Effort, caps: &Caps) -> Effort {
    let lowest = caps.levels.first().copied();
    match (asked, caps.kind) {
        (Effort::Default, _) | (_, Kind::None | Kind::Always) => Effort::Default,
        // what it refused goes without a level; the rest, as asked, the API deciding
        (Effort::None, Kind::Unknown) if !caps.off => Effort::Default,
        (_, Kind::Unknown) if remote_refused(asked, caps) => Effort::Default,
        (_, Kind::Unknown) => asked,
        (Effort::None, _) if caps.off => Effort::None,
        (Effort::None, _) => lowest.unwrap_or(Effort::Default),
        _ if caps.levels.is_empty() => asked,
        _ => caps
            .levels
            .iter()
            .rev()
            .find(|&&level| level <= asked)
            .copied()
            .or(lowest)
            .unwrap_or(Effort::Default),
    }
}

/// Whether a remote API's model refused level `asked`: one of the common levels it no longer
/// offers.
fn remote_refused(asked: Effort, caps: &Caps) -> bool {
    [Effort::Low, Effort::Medium, Effort::High].contains(&asked) && !caps.levels.contains(&asked)
}

/// The level a model on `runner` reasons at when `asked` for one: clamped to its caps (see
/// [`clamp`]). FLM keeps the level it was last sent, so its default is sent as the level it is.
pub fn used(asked: Effort, caps: &Caps, runner: Runner) -> Effort {
    match clamp(asked, caps) {
        Effort::Default if runner == Runner::Flm => caps.default.unwrap_or(Effort::Default),
        used => used,
    }
}

/// Puts the level `used` in a chat request in the names its runner reads (`request` as
/// `flm::translate` made it): whether it thinks, and the level, where the model has its own.
/// `default` sends nothing.
pub fn apply(used: Effort, caps: &Caps, runner: Runner, request: &mut Map<String, Value>) {
    if used == Effort::Default {
        return;
    }
    let thinks = used != Effort::None;
    let own_levels = caps.via == Via::Native && !caps.levels.is_empty();
    match runner {
        Runner::Flm => {
            request.insert("think".into(), json!(thinks));
            if own_levels {
                request.insert("reasoning_effort".into(), json!(used.name()));
            }
        }
        Runner::Llama => {
            let kwargs = request
                .entry("chat_template_kwargs")
                .or_insert_with(|| Value::Object(Map::new()));
            if let Value::Object(kwargs) = kwargs {
                kwargs.insert("enable_thinking".into(), json!(thinks));
            }
            // llama.cpp turns thinking off for none itself; a template that lists no none
            // may refuse it as a level
            if own_levels && thinks {
                request.insert("reasoning_effort".into(), json!(used.name()));
            } else {
                request.remove("reasoning_effort");
            }
        }
        Runner::Remote => {
            request.insert("reasoning_effort".into(), json!(used.name()));
        }
    }
}

/// What a reply's stats say of its reasoning (`stats.reasoning`): the level used, the one
/// asked for when it was clamped, and on llama.cpp how its last round's thinking went (see
/// [`Thinking`]). `cut`: the thinking ran into its budget. Nothing for a model that doesn't
/// reason.
pub fn stats(asked: Effort, used: Effort, caps: &Caps, last: Thinking, cut: bool) -> Option<Value> {
    if caps.kind == Kind::None {
        return None;
    }
    let mut said = json!({"level": used.name()});
    if asked != used && asked != Effort::Default {
        said["asked"] = json!(asked.name());
    }
    match last {
        Thinking::Budget(budget) if cut => said["budget"] = json!(budget),
        Thinking::Skipped => said["skipped"] = json!(true),
        _ => {}
    }
    Some(said)
}

/// A round's room in the context, as the turn measured it: what the round may write, thinking
/// and answer together (`room`), and what of that is kept for the answer (`reserve`). The turn
/// sends it in Nektar's own `reasoning_room` field; the budget is worked out of it once the
/// model's caps are known.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Room {
    pub room: u64,
    pub reserve: u64,
}

/// The line llama.cpp writes when a round's thinking runs into its budget, before it closes
/// the thinking: the model answers after it.
pub const CLOSING_LINE: &str = "Time to answer.";
/// What the closing line and the end of the thinking take, in tokens.
const CLOSING_TOKENS: u64 = 16;
/// The least a round thinks with: with less room than this, it doesn't think.
const BUDGET_FLOOR: u64 = 1024;
/// Nektar's budgets, for a model that thinks only on and off: each level's share of the room
/// left for thinking, in percent, and the most it may take (Gemini 2.5's ranges, and Qwen's
/// 32k output). Without a ceiling, a large context would mean an hour of thinking.
const BUDGETS: [(Effort, u64, u64); 3] = [
    (Effort::Low, 20, 4096),
    (Effort::Medium, 50, 16_384),
    (Effort::High, 80, 32_768),
];

/// How a round's thinking is held to the room it has (llama.cpp's budgets).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Thinking {
    /// not a round that thinks, or a runner without budgets
    #[default]
    Free,
    /// it thinks for at most these tokens
    Budget(u64),
    /// too little room is left to think: it answers without thinking
    Skipped,
}

/// How a round at level `used` thinks in `room`: within the room left once the answer has its
/// reserve and the closing line its tokens (the think room). A model with levels of its own
/// decides how long to think at its level, the think room only keeping the answer its room;
/// a model that thinks only on and off thinks for its level's share of the think room.
pub fn thinking(used: Effort, caps: &Caps, room: Room) -> Thinking {
    if !caps.budgets || used == Effort::None {
        return Thinking::Free;
    }
    let think_room = room.room.saturating_sub(room.reserve + CLOSING_TOKENS);
    if think_room < BUDGET_FLOOR {
        // a model that can't stop thinking thinks in what there is
        return if caps.off {
            Thinking::Skipped
        } else {
            Thinking::Budget(think_room)
        };
    }
    let share = BUDGETS.iter().find(|(level, ..)| *level == used);
    let budget = match (caps.via, share) {
        (Via::Budget, Some(&(_, percent, ceiling))) => (think_room * percent / 100)
            .clamp(BUDGET_FLOOR, ceiling)
            .min(think_room),
        _ => think_room,
    };
    Thinking::Budget(budget)
}

/// Holds a llama.cpp round's request (in the runner's names) to its `room`: the thinking
/// budget with its closing line, and `max_tokens` so that the reply can't run past the context.
/// A set output limit stays where it is lower.
pub fn apply_room(thinking: Thinking, room: Room, request: &mut Map<String, Value>) {
    let limit = request.get("max_tokens").and_then(Value::as_u64);
    let most = match thinking {
        Thinking::Budget(budget) => {
            request.insert("reasoning_budget_tokens".into(), json!(budget));
            request.insert("reasoning_budget_message".into(), json!(CLOSING_LINE));
            budget + CLOSING_TOKENS + room.reserve
        }
        // The thinking ends as it begins. Turned off, the prompt would begin differently (the
        // templates of Qwen 4 and Gemma 4 say there whether to think), and llama.cpp would read
        // all of it again.
        Thinking::Skipped => {
            request.insert("reasoning_budget_tokens".into(), json!(0));
            limit.unwrap_or(room.room)
        }
        Thinking::Free => limit.unwrap_or(room.room),
    };
    request.insert("max_tokens".into(), json!(most.min(room.room)));
}

/// What was found of a llama.cpp model, kept with what it was found of.
#[derive(Clone, Serialize, Deserialize)]
struct Found {
    /// the model file's size and time, as [`file_key`] makes them
    file: String,
    caps: Caps,
}

/// The llama.cpp models' caps as found, by model, and kept in `reasoning-caps.json`.
pub struct LlamaCaps {
    path: PathBuf,
    found: Mutex<HashMap<String, Found>>,
    /// the models found since this server started: each is found again at its first load
    fresh: Mutex<HashSet<String>>,
}

impl LlamaCaps {
    /// The caps kept in `data_dir`.
    pub fn new(data_dir: &Path) -> Self {
        let path = data_dir.join("reasoning-caps.json");
        let found = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        LlamaCaps {
            path,
            found: Mutex::new(found),
            fresh: Mutex::new(HashSet::new()),
        }
    }

    /// What was found of `model`, whose file is `file` (see [`file_key`]), when it was found of
    /// that file.
    pub fn get(&self, model: &str, file: &str) -> Option<Caps> {
        let found = self.found.lock();
        found
            .get(model)
            .filter(|found| found.file == file)
            .map(|found| found.caps.clone())
    }

    /// Whether `model` was found since this server started.
    pub fn is_fresh(&self, model: &str) -> bool {
        self.fresh.lock().contains(model)
    }

    /// Keeps what was found of `model`, whose file is `file`.
    pub fn keep(&self, model: &str, file: &str, caps: Caps) {
        self.fresh.lock().insert(model.to_owned());
        let text = {
            let mut found = self.found.lock();
            let found_now = Found {
                file: file.to_owned(),
                caps,
            };
            if found
                .get(model)
                .is_some_and(|old| old.file == found_now.file && old.caps == found_now.caps)
            {
                return;
            }
            found.insert(model.to_owned(), found_now);
            serde_json::to_vec_pretty(&*found).expect("caps serialize")
        };
        if let Err(error) = std::fs::write(&self.path, text) {
            tracing::warn!("keeping the models' reasoning levels: {error}");
        }
    }
}

/// A model file as its caps are kept by: its size and the time it was written.
pub fn file_key(path: &Path) -> String {
    let Ok(meta) = std::fs::metadata(path) else {
        return String::new();
    };
    let time = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |time| time.as_secs());
    format!("{}:{time}", meta.len())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use Effort::{High, Low, Max, Medium, Minimal, Xhigh};

    #[test]
    fn an_effort_goes_by_its_name() {
        assert_eq!(Effort::named("xhigh"), Some(Xhigh));
        assert_eq!(Effort::named("off"), Some(Effort::None));
        assert_eq!(Effort::named("ultra"), None);
        assert_eq!(serde_json::to_value(Xhigh).unwrap(), json!("xhigh"));
        assert_eq!(
            serde_json::from_value::<Effort>(json!("default")).unwrap(),
            Effort::Default
        );
        assert!(Minimal < Low && Low < Max);
        assert!(!Effort::None.is_level() && !Effort::Default.is_level() && Low.is_level());
    }

    #[test]
    fn a_chat_without_a_level_takes_the_default_in_settings() {
        let settings = |value: Value| value.as_object().unwrap().clone();
        let set = settings(json!({"reasoning": "low", "reason": false}));
        assert_eq!(chat_level(Some(Xhigh), &set), Xhigh);
        assert_eq!(chat_level(None, &set), Low);
        // settings from before there were levels
        assert_eq!(
            chat_level(None, &settings(json!({"reason": false}))),
            Effort::None
        );
        assert_eq!(
            chat_level(None, &settings(json!({"reason": true}))),
            Effort::Default
        );
        assert_eq!(chat_level(None, &settings(json!({}))), Effort::Default);
    }

    #[test]
    fn a_level_a_model_hasn_t_goes_to_the_nearest_below() {
        let qwen4 = llama_caps(
            &json!({"reasoning_effort_levels": ["low", "high", "xhigh"]}),
            true,
            Some(High),
        );
        assert_eq!(clamp(Medium, &qwen4), Low);
        assert_eq!(clamp(Max, &qwen4), Xhigh);
        assert_eq!(clamp(Minimal, &qwen4), Low);
        assert_eq!(clamp(High, &qwen4), High);
        assert_eq!(clamp(Effort::None, &qwen4), Effort::None);
        assert_eq!(clamp(Effort::Default, &qwen4), Effort::Default);
        // gpt-oss can't stop thinking: its lowest level
        let gpt = flm_caps(&json!({"family": "gpt-oss", "think": true}));
        assert_eq!(clamp(Effort::None, &gpt), Low);
        // FLM keeps the last level: its default is sent as the level it is
        assert_eq!(used(Effort::Default, &gpt, Runner::Flm), Low);
        // on and off: any level turns it on
        let on_off = flm_caps(&json!({"family": "qwen3", "think_toggleable": true}));
        assert_eq!(clamp(Xhigh, &on_off), Xhigh);
        assert_eq!(used(Effort::Default, &on_off, Runner::Flm), Effort::None);
        // nothing to choose
        assert_eq!(clamp(High, &Caps::none()), Effort::Default);
        let always = flm_caps(&json!({"family": "qwen3.8-mtp", "think": true}));
        assert_eq!(clamp(Effort::None, &always), Effort::Default);
        // a remote API decides
        assert_eq!(clamp(Max, &Caps::remote()), Max);
    }

    #[test]
    fn each_runner_is_sent_the_level_in_its_own_names() {
        let sent = |used: Effort, caps: &Caps, runner: Runner| {
            let mut request = Map::new();
            apply(used, caps, runner, &mut request);
            Value::Object(request)
        };
        let gpt = flm_caps(&json!({"family": "gpt-oss", "think": true}));
        assert_eq!(
            sent(Medium, &gpt, Runner::Flm),
            json!({"think": true, "reasoning_effort": "medium"})
        );
        let hy = flm_caps(&json!({"family": "hy-memory"}));
        assert_eq!(
            sent(Effort::None, &hy, Runner::Flm),
            json!({"think": false, "reasoning_effort": "none"})
        );
        let on_off = flm_caps(&json!({"family": "qwen3", "think_toggleable": true}));
        assert_eq!(sent(High, &on_off, Runner::Flm), json!({"think": true}));

        let qwen4 = llama_caps(
            &json!({"reasoning_effort_levels": ["low", "high", "xhigh"]}),
            true,
            Some(High),
        );
        assert_eq!(
            sent(Xhigh, &qwen4, Runner::Llama),
            json!({"chat_template_kwargs": {"enable_thinking": true}, "reasoning_effort": "xhigh"})
        );
        assert_eq!(
            sent(Effort::None, &qwen4, Runner::Llama),
            json!({"chat_template_kwargs": {"enable_thinking": false}})
        );
        // Gemma 4's budget levels aren't its template's
        assert_eq!(
            sent(Medium, &llama_header_caps(true), Runner::Llama),
            json!({"chat_template_kwargs": {"enable_thinking": true}})
        );
        assert_eq!(
            sent(Effort::None, &Caps::remote(), Runner::Remote),
            json!({"reasoning_effort": "none"})
        );
        // the model's own choice: nothing
        assert_eq!(sent(Effort::Default, &qwen4, Runner::Llama), json!({}));
    }

    #[test]
    fn the_stats_say_the_level_used_and_the_one_asked_when_it_was_clamped() {
        let qwen4 = llama_caps(
            &json!({"reasoning_effort_levels": ["low", "high", "xhigh"]}),
            true,
            Some(High),
        );
        let free = Thinking::Free;
        assert_eq!(
            stats(Medium, Low, &qwen4, free, false),
            Some(json!({"level": "low", "asked": "medium"}))
        );
        assert_eq!(
            stats(High, High, &qwen4, free, false),
            Some(json!({"level": "high"}))
        );
        assert_eq!(
            stats(Effort::Default, Effort::Default, &qwen4, free, false),
            Some(json!({"level": "default"}))
        );
        assert_eq!(
            stats(High, Effort::Default, &Caps::none(), free, false),
            None
        );
        // the budget when it cut the thinking short, and a round that had no room to think
        assert_eq!(
            stats(High, High, &qwen4, Thinking::Budget(900), true),
            Some(json!({"level": "high", "budget": 900}))
        );
        assert_eq!(
            stats(High, High, &qwen4, Thinking::Budget(900), false),
            Some(json!({"level": "high"}))
        );
        assert_eq!(
            stats(High, High, &qwen4, Thinking::Skipped, false),
            Some(json!({"level": "high", "skipped": true}))
        );
    }

    #[test]
    fn a_round_thinks_within_the_room_its_answer_leaves() {
        let qwen4 = llama_caps(
            &json!({"reasoning_effort_levels": ["low", "high", "xhigh"]}),
            true,
            Some(High),
        );
        let gemma = llama_header_caps(true);
        let room = |room| Room {
            room,
            reserve: 8192,
        };
        // a model's own levels: the room left, so the answer keeps its reserve
        assert_eq!(
            thinking(Low, &qwen4, room(90_000)),
            Thinking::Budget(90_000 - 8192 - 16)
        );
        // budget levels: a share, held to a ceiling
        assert_eq!(thinking(Low, &gemma, room(90_000)), Thinking::Budget(4096));
        assert_eq!(
            thinking(Medium, &gemma, room(20_000)),
            Thinking::Budget((20_000 - 8208) / 2)
        );
        assert_eq!(
            thinking(High, &gemma, room(500_000)),
            Thinking::Budget(32_768)
        );
        // and a floor, but never past the room
        assert_eq!(thinking(Low, &gemma, room(9500)), Thinking::Budget(1024));
        assert_eq!(
            thinking(Effort::Default, &gemma, room(12_000)),
            Thinking::Budget(12_000 - 8208)
        );
        // late in a long turn: too little room to think
        assert_eq!(thinking(High, &qwen4, room(9000)), Thinking::Skipped);
        // off, or not llama.cpp
        assert_eq!(thinking(Effort::None, &qwen4, room(90_000)), Thinking::Free);
        let gpt = flm_caps(&json!({"family": "gpt-oss", "think": true}));
        assert_eq!(thinking(Low, &gpt, room(90_000)), Thinking::Free);
    }

    #[test]
    fn a_round_s_request_can_t_run_past_the_context() {
        let held = |thinking: Thinking, limit: Option<u64>| {
            let mut request = Map::new();
            if let Some(limit) = limit {
                request.insert("max_tokens".into(), json!(limit));
            }
            apply_room(
                thinking,
                Room {
                    room: 20_000,
                    reserve: 4096,
                },
                &mut request,
            );
            Value::Object(request)
        };
        let budget = held(Thinking::Budget(6000), None);
        assert_eq!(budget["reasoning_budget_tokens"], 6000);
        assert_eq!(budget["reasoning_budget_message"], CLOSING_LINE);
        // the budget, the closing line and the answer's reserve
        assert_eq!(budget["max_tokens"], 6000 + 16 + 4096);
        assert_eq!(held(Thinking::Budget(16_000), None)["max_tokens"], 20_000);
        assert_eq!(held(Thinking::Free, None)["max_tokens"], 20_000);
        assert_eq!(held(Thinking::Free, Some(512))["max_tokens"], 512);
        let skipped = held(Thinking::Skipped, Some(30_000));
        assert_eq!(skipped["reasoning_budget_tokens"], 0);
        // the prompt stays as it was, for the runner's cache
        assert!(skipped.get("chat_template_kwargs").is_none());
        assert_eq!(skipped["max_tokens"], 20_000);
    }

    #[test]
    fn flm_has_levels_for_three_families_and_on_and_off_for_the_rest() {
        let caps = |details: Value| flm_caps(&details);
        let gpt = caps(json!({"family": "gpt-oss", "think": true, "think_toggleable": false}));
        assert_eq!(
            (gpt.kind, gpt.levels.clone(), gpt.off, gpt.default),
            (Kind::Levels, vec![Low, Medium, High], false, Some(Low))
        );
        let hy = caps(json!({"family": "hy-memory", "think": false}));
        assert_eq!(
            (hy.levels, hy.off, hy.default),
            (vec![Low, High], true, Some(Effort::None))
        );
        let inkling = caps(json!({"family": "inkling-2", "think": true, "think_toggleable": true}));
        assert_eq!(inkling.levels, vec![Minimal, Low, Medium, High, Xhigh, Max]);
        assert_eq!(inkling.default, Some(High));
        // Qwen 3.8, Gemma 4: on or off
        let qwen = caps(json!({"family": "qwen3.5", "think": true, "think_toggleable": true}));
        assert_eq!(
            (qwen.kind, qwen.levels.len(), qwen.off),
            (Kind::Levels, 0, true)
        );
        assert_eq!(qwen.default, Some(High));
        // off unless asked
        let small = caps(json!({"family": "qwen3", "think": false, "think_toggleable": true}));
        assert_eq!(small.default, Some(Effort::None));
        // always thinks
        let mtp = caps(json!({"family": "qwen3.8-mtp", "think": true}));
        assert_eq!((mtp.kind, mtp.off), (Kind::Always, false));
        assert_eq!(
            caps(json!({"family": "hunyuan", "think": false})).kind,
            Kind::None
        );
        assert!(!gpt.budgets && gpt.via == Via::Native);
    }

    #[test]
    fn llama_cpp_s_levels_come_from_the_template() {
        // Qwen 3.8: high renders as xhigh, the default; minimal and max raise
        let qwen38 = json!({"supports_reasoning_effort": true,
            "reasoning_effort_levels": ["low", "medium", "xhigh"],
            "reasoning_effort_rejected": ["minimal", "max"]});
        let caps = llama_caps(&qwen38, true, Some(Xhigh));
        assert_eq!(caps.levels, vec![Low, Medium, Xhigh]);
        assert_eq!(
            (caps.kind, caps.via, caps.off, caps.default),
            (Kind::Levels, Via::Native, true, Some(Xhigh))
        );
        assert!(caps.budgets);
        // Qwen 4 (b13148, measured): medium is a 400, high is the default
        let qwen4 = json!({"reasoning_effort_levels": ["low", "high", "xhigh"],
            "reasoning_effort_rejected": ["minimal", "medium", "max"],
            "supports_preserve_reasoning": true, "supports_reasoning_effort": true});
        assert_eq!(
            llama_caps(&qwen4, true, Some(High)).levels,
            vec![Low, High, Xhigh]
        );
        // a template that lists none as a level: thinking off isn't a level
        let with_none = json!({"reasoning_effort_levels": ["none", "low", "high"]});
        assert_eq!(llama_caps(&with_none, false, None).levels, vec![Low, High]);
        assert!(!llama_caps(&with_none, false, None).off);
        // Gemma 4 reads only enable_thinking: Nektar's budgets
        let gemma = json!({"supports_reasoning_effort": false});
        let caps = llama_caps(&gemma, true, None);
        assert_eq!(
            (caps.via, caps.levels.clone(), caps.off),
            (Via::Budget, vec![Low, Medium, High], true)
        );
        assert_eq!(caps, llama_header_caps(true));
        // nor that: it doesn't think
        assert_eq!(llama_caps(&gemma, false, None).kind, Kind::None);
    }

    #[test]
    fn the_default_is_the_level_whose_render_matches_none_sent() {
        let renders = vec![
            (Low, "brief".to_owned()),
            (High, "plain".to_owned()),
            (Xhigh, "careful".to_owned()),
        ];
        assert_eq!(default_of("plain", &renders), Some(High));
        assert_eq!(default_of("other", &renders), None);
    }

    #[test]
    fn found_caps_are_kept_by_the_model_file() {
        let dir = tempfile::tempdir().unwrap();
        let kept = LlamaCaps::new(dir.path());
        assert_eq!(kept.get("qwen4", "1:2"), None);
        assert!(!kept.is_fresh("qwen4"));
        let caps = llama_caps(
            &json!({"reasoning_effort_levels": ["low", "high"]}),
            true,
            Some(High),
        );
        kept.keep("qwen4", "1:2", caps.clone());
        assert_eq!(kept.get("qwen4", "1:2"), Some(caps.clone()));
        assert!(kept.is_fresh("qwen4"));
        // a file that changed is found again
        assert_eq!(kept.get("qwen4", "1:3"), None);
        // and a server started again reads what was found, to find it again at the first load
        let again = LlamaCaps::new(dir.path());
        assert_eq!(again.get("qwen4", "1:2"), Some(caps));
        assert!(!again.is_fresh("qwen4"));
        let file = dir.path().join("reasoning-caps.json");
        assert!(
            file_key(&file).starts_with(&format!("{}:", std::fs::metadata(&file).unwrap().len()))
        );
        assert_eq!(file_key(&dir.path().join("gone")), "");
    }
}
