//! What nektar adds between the page and the model runners, FastFlowLM's `flm serve` and
//! llama.cpp's `llama-server`.
//!
//! FLM 1.0.14 speaks the OpenAI API but names a few request fields differently, lists every
//! catalog model whether it is installed or not, and has no `/health` or `/profile`. llama.cpp
//! turns thinking on and off through its chat template. This module closes those gaps:
//!
//! - [`translate`]: a chat request in the names the runner reads, with usage always requested
//! - [`filter_models`]: `/v1/models` narrowed to installed models
//! - [`UsageSniffer`]: the usage object (and llama.cpp's timings), found in a reply as it passes
//! - [`Activity`]: the requests in flight and finished, and one record per turn for `/profile`

use std::collections::{HashSet, VecDeque};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use serde_json::{Map, Value, json};

use crate::catalog::{Catalog, Entries};
use crate::json::{is_truthy, number};
use crate::num::count;
use crate::prompt_parts::Uncounted;
use crate::runner::Runner;

/// Turns kept for `/profile`.
const MAX_TURNS: usize = 200;

/// Fields of colibri's engine that the page may still send and FLM doesn't know.
const PAGE_ONLY_FIELDS: [&str; 2] = ["cache_slot", "context_compaction"];

/// The page's chat request in the names the runner reads: `enable_thinking` is FLM's `think`,
/// and llama.cpp's chat template's `enable_thinking`; `max_completion_tokens` is `max_tokens`.
/// An API elsewhere gets OpenAI's own names, and no `enable_thinking`, which isn't one of them:
/// whether its model thinks is the model's. Nor does it get its models' earlier reasoning back,
/// which some refuse (DeepSeek's). A streamed reply always ends with usage, which
/// `/profile` is made of.
pub fn translate(mut request: Map<String, Value>, runner: Runner) -> Map<String, Value> {
    if let Some(thinking) = request.remove("enable_thinking") {
        let thinking = Value::Bool(is_truthy(&thinking));
        match runner {
            Runner::Flm => {
                request.insert("think".into(), thinking);
            }
            Runner::Llama => {
                let kwargs = request
                    .entry("chat_template_kwargs")
                    .or_insert_with(|| Value::Object(Map::new()));
                if let Value::Object(kwargs) = kwargs {
                    kwargs.entry("enable_thinking").or_insert(thinking);
                }
            }
            Runner::Remote => {}
        }
    }
    if runner != Runner::Remote
        && let Some(limit) = request.remove("max_completion_tokens")
    {
        request.entry("max_tokens").or_insert(limit);
    }
    if runner == Runner::Remote
        && let Some(Value::Array(messages)) = request.get_mut("messages")
    {
        for message in messages.iter_mut().filter_map(Value::as_object_mut) {
            message.remove("reasoning_content");
        }
    }
    for field in PAGE_ONLY_FIELDS {
        request.remove(field);
    }
    if request.get("stream").is_some_and(is_truthy) {
        let mut options = match request.remove("stream_options") {
            Some(Value::Object(options)) => options,
            _ => Map::new(),
        };
        options.insert("include_usage".into(), Value::Bool(true));
        request.insert("stream_options".into(), Value::Object(options));
    }
    request
}

/// FLM's `/v1/models` reply, narrowed to the models that are installed (by `ready`, the `flm`
/// command's word, or else by the files on disk) and not being downloaded (`pending`). Each
/// model's `input_modalities` is copied up from `architecture`, where the page looks for it.
pub fn filter_models(
    mut data: Value,
    ready: Option<&HashSet<String>>,
    pending: &HashSet<String>,
    all_models: bool,
    catalog: &Catalog,
) -> Value {
    let Some(models) = data.get_mut("data").and_then(Value::as_array_mut) else {
        return data;
    };
    let entries = if ready.is_none() && !all_models {
        catalog.entries()
    } else {
        Default::default()
    };
    let installed = |tag: &str| match ready {
        Some(ready) => ready.contains(tag),
        None => catalog.installed(entries.get(tag), &entries),
    };

    let kept = std::mem::take(models)
        .into_iter()
        .filter_map(|model| {
            let Value::Object(mut model) = model else {
                return None;
            };
            if !all_models {
                let tag = model.get("id").and_then(Value::as_str)?;
                if pending.contains(tag) || !installed(tag) {
                    return None;
                }
            }
            let modalities = model
                .get("architecture")
                .and_then(|a| a.get("input_modalities"))
                .cloned();
            if let Some(modalities) = modalities.filter(is_truthy) {
                model.entry("input_modalities").or_insert(modalities);
            }
            Some(Value::Object(model))
        })
        .collect();
    *models = kept;
    data
}

/// Fed a reply's bytes as they pass; finds the last usage object, and llama.cpp's `timings`, in
/// an SSE stream's `data: {...}` events or, for a reply that isn't a stream, in its whole JSON
/// body.
#[derive(Default)]
pub struct UsageSniffer {
    usage: Option<Map<String, Value>>,
    timings: Option<Map<String, Value>>,
    /// the stream since the last complete event, carriage returns left out
    pending: Vec<u8>,
    /// the reply from its start, in case it is plain JSON
    plain: Vec<u8>,
    is_stream: bool,
    /// the stream said that the reply is done: with a finish reason, or `[DONE]`
    said_done: bool,
    /// when the first of the reply's text came, reasoning or content
    first_token: Option<Instant>,
}

impl UsageSniffer {
    /// The most of a plain JSON reply kept to look for usage in.
    const MAX_PLAIN: usize = 4 << 20;

    pub fn feed(&mut self, piece: &[u8]) {
        if self.plain.len() < Self::MAX_PLAIN {
            self.plain.extend_from_slice(piece);
        }
        // JSON escapes its line breaks, so the only carriage returns are SSE's CRLF.
        self.pending.extend(piece.iter().filter(|&&b| b != b'\r'));
        while let Some(end) = self.pending.windows(2).position(|w| w == b"\n\n") {
            let event: Vec<u8> = self.pending.drain(..end + 2).collect();
            self.read_event(&event);
        }
    }

    fn read_event(&mut self, event: &[u8]) {
        for line in event.split(|&b| b == b'\n') {
            let Some(data) = line.strip_prefix(b"data:") else {
                continue;
            };
            self.is_stream = true;
            if self.first_token.is_none() && writes(data) {
                self.first_token = Some(Instant::now());
            }
            self.said_done |= ends(data);
            if !data
                .windows(7)
                .any(|w| w == b"\"usage\"" || w == b"timings")
            {
                continue;
            }
            self.take_from(data);
        }
    }

    /// Keeps the usage and timings of one JSON object, where it has them.
    fn take_from(&mut self, json: &[u8]) {
        let Ok(value) = serde_json::from_slice::<Value>(json.trim_ascii()) else {
            return;
        };
        if let Some(usage) = object_in(&value, "usage") {
            self.usage = Some(usage);
        }
        if let Some(timings) = object_in(&value, "timings") {
            self.timings = Some(timings);
        }
    }

    /// Whether the stream, which has ended, said that the reply is done; one that didn't broke off.
    pub fn said_done(&mut self) -> bool {
        self.read_rest();
        self.said_done
    }

    /// Reads a last event that no blank line follows.
    fn read_rest(&mut self) {
        if !self.pending.iter().all(u8::is_ascii_whitespace) {
            let rest = std::mem::take(&mut self.pending);
            self.read_event(&rest);
        }
    }

    /// The usage and timings found, once the reply has ended.
    pub fn finish(&mut self) -> Measured {
        self.read_rest();
        if !self.is_stream && self.usage.is_none() && !self.plain.is_empty() {
            let plain = std::mem::take(&mut self.plain);
            self.take_from(&plain);
        }
        Measured {
            usage: self.usage.clone(),
            timings: self.timings.clone(),
            first_token: self.first_token,
        }
    }
}

/// Whether a streamed event has some of the reply's text in it: a content or reasoning that
/// isn't empty.
fn writes(data: &[u8]) -> bool {
    // a tool call's arguments too: a reply may be nothing else
    let fields: [&[u8]; 4] = [
        b"\"content\":\"",
        b"\"reasoning_content\":\"",
        b"\"reasoning\":\"",
        b"\"arguments\":\"",
    ];
    fields.iter().any(|field| {
        data.windows(field.len())
            .position(|w| w == *field)
            .is_some_and(|at| data.get(at + field.len()).is_some_and(|&b| b != b'"'))
    })
}

/// Whether a streamed event says that the reply is done: it has a finish reason, or is `[DONE]`.
/// In a reply's text the quotes are escaped, so what it says there doesn't count.
fn ends(data: &[u8]) -> bool {
    const REASON: &[u8] = b"\"finish_reason\":";
    data.trim_ascii() == b"[DONE]"
        || data
            .windows(REASON.len())
            .position(|w| w == REASON)
            .is_some_and(|at| {
                data[at + REASON.len()..]
                    .trim_ascii_start()
                    .starts_with(b"\"")
            })
}

/// What a reply said about itself: the usage object, and llama.cpp's timings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Measured {
    pub usage: Option<Map<String, Value>>,
    pub timings: Option<Map<String, Value>>,
    /// when the first of the reply's text came, for a runner that doesn't time itself
    pub first_token: Option<Instant>,
}

/// The non-empty object at `key` of a JSON object.
fn object_in(value: &Value, key: &str) -> Option<Map<String, Value>> {
    match value.get(key)? {
        Value::Object(object) if !object.is_empty() => Some(object.clone()),
        _ => None,
    }
}

/// How a chat request ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Completed,
    Failed,
    /// the page went away first
    Cancelled,
}

/// The chat requests in flight and finished, and a record of each finished turn.
#[derive(Default)]
pub struct Activity {
    state: Mutex<ActivityState>,
}

#[derive(Default)]
struct ActivityState {
    /// the last model a chat asked for
    model: Option<String>,
    /// its runner
    runner: Option<Runner>,
    active: u64,
    completed: u64,
    failed: u64,
    cancelled: u64,
    turns: VecDeque<Value>,
    /// the latest turn's prompt, when its llama.cpp model's tokenizer can count it
    uncounted: Option<Uncounted>,
}

impl Activity {
    pub fn begin(&self, model: Option<&str>, runner: Runner) {
        let mut state = self.state.lock();
        if let Some(model) = model.filter(|m| !m.is_empty()) {
            state.model = Some(model.to_owned());
            state.runner = Some(runner);
        }
        state.active += 1;
    }

    /// The latest turn's prompt to count, once: none when it was, or when its model isn't a
    /// llama.cpp one.
    pub fn take_uncounted(&self) -> Option<Uncounted> {
        self.state.lock().uncounted.take()
    }

    /// The turn `id`'s parts as its model's tokenizer counted them (see
    /// [`crate::prompt_parts::count`]), in place of the guess.
    pub fn counted(&self, id: u64, fields: Map<String, Value>) {
        let mut state = self.state.lock();
        if let Some(turn) = state.turns.iter_mut().find(|t| t["id"] == id) {
            for (key, value) in fields {
                turn[key.as_str()] = value;
            }
        }
    }

    /// A request ended, recorded as `turn`; `uncounted`: its prompt, for its model's tokenizer
    /// to count when asked. A turn recorded drops the one before's prompt.
    pub fn end(&self, outcome: Outcome, turn: Option<Value>, uncounted: Option<Uncounted>) {
        let mut state = self.state.lock();
        state.active -= 1;
        match outcome {
            Outcome::Completed => state.completed += 1,
            Outcome::Failed => state.failed += 1,
            Outcome::Cancelled => state.cancelled += 1,
        }
        if let Some(turn) = turn {
            state.uncounted = uncounted;
            state.turns.push_back(turn);
            if state.turns.len() > MAX_TURNS {
                state.turns.pop_front();
            }
        }
    }

    pub fn turns(&self) -> Vec<Value> {
        self.state.lock().turns.iter().cloned().collect()
    }

    /// The last model asked for.
    pub fn model(&self) -> Option<String> {
        self.state.lock().model.clone()
    }

    /// The runner of the last model asked for: FLM's until one is.
    pub fn runner(&self) -> Runner {
        self.state.lock().runner.unwrap_or(Runner::Flm)
    }

    /// `/health`'s scheduler: FLM serves one request at a time and queues none.
    pub fn scheduler(&self) -> Scheduler {
        let state = self.state.lock();
        Scheduler {
            active: state.active,
            queued: 0,
            capacity: 1,
            max_queue: 0,
            completed: state.completed,
            failed: state.failed,
            cancelled: state.cancelled,
        }
    }
}

/// The chat requests in flight and those that ended, counted since nektar started.
#[derive(serde::Serialize, ts_rs::TS)]
#[ts(rename = "HealthScheduler")]
pub struct Scheduler {
    pub active: u64,
    pub queued: u64,
    pub capacity: u64,
    pub max_queue: u64,
    pub completed: u64,
    /// ended with an error
    pub failed: u64,
    /// left by who asked, before the end
    pub cancelled: u64,
}

/// What a turn was, besides what its reply said about itself.
pub struct TurnFacts<'a> {
    pub model: &'a Value,
    pub runner: Runner,
    /// the whole turn, in seconds
    pub wall_s: f64,
    /// the load nektar waited for before the request went out, in seconds
    pub load_s: f64,
    /// when the first of the reply's text came, in seconds from the start
    pub first_token_s: Option<f64>,
}

/// One `/profile` turn, from FLM's usage object or llama.cpp's usage and timings; its durations
/// are in seconds. A remote API that is a llama-server sends its timings too, and the network's
/// time is left to the rest of the turn; another's turn is timed as it streamed: reading the
/// prompt until the first token, writing from then on. None when the reply said nothing about
/// itself.
pub fn turn_record(measured: &Measured, facts: &TurnFacts) -> Option<Value> {
    let empty = Map::new();
    let usage = measured.usage.as_ref();
    let timings = measured.timings.as_ref();
    if usage.is_none() && timings.is_none() {
        return None;
    }
    let num = |key: &str| number(usage.unwrap_or(&empty).get(key));
    let time = |key: &str| number(timings.unwrap_or(&empty).get(key));
    let cached = match usage.and_then(|u| u.get("prompt_tokens_details")) {
        Some(Value::Object(details)) => count(number(details.get("cached_tokens"))),
        _ => count(time("cache_n")),
    };
    let prompt = match count(num("prompt_tokens")) {
        0 => count(time("prompt_n") + time("cache_n")),
        n => n,
    };
    let completion = match count(num("completion_tokens")) {
        0 => count(time("predicted_n")),
        n => n,
    };
    let prefix_cache = usage
        .and_then(|u| u.get("flm_prefix_cache"))
        .filter(|v| v.is_object())
        .cloned();
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    let mut turn = json!({
        "at": at,
        "model": facts.model,
        "runner": facts.runner.id(),
        "prompt_tokens": prompt,
        "completion_tokens": completion,
        "wall_s": facts.wall_s,
        "cached_tokens": cached,
        "prefix_cache": prefix_cache,
    });
    if facts.runner == Runner::Remote && timings.is_none() {
        let first = facts.first_token_s.unwrap_or(facts.wall_s);
        let writing = facts.wall_s - first;
        let rate = |tokens: u64, seconds: f64| {
            if seconds > 0.0 {
                tokens as f64 / seconds
            } else {
                0.0
            }
        };
        turn["load_s"] = json!(0.0);
        turn["prefill_s"] = json!(first);
        turn["decode_s"] = json!(writing);
        turn["prefill_tps"] = json!(rate(prompt.saturating_sub(cached), first));
        turn["decode_tps"] = json!(rate(completion, writing));
    } else if timings.is_some() {
        // nothing is loaded for a remote API, which loads its model itself
        let load = if facts.runner == Runner::Remote {
            0.0
        } else {
            facts.load_s
        };
        turn["load_s"] = json!(load);
        turn["prefill_s"] = json!(time("prompt_ms") / 1000.0);
        turn["decode_s"] = json!(time("predicted_ms") / 1000.0);
        turn["prefill_tps"] = json!(time("prompt_per_second"));
        turn["decode_tps"] = json!(time("predicted_per_second"));
        if let Some(drafted) = timings.and_then(|t| t.get("draft_n")) {
            turn["draft_tokens"] = json!(count(number(Some(drafted))));
            turn["draft_accepted"] = json!(count(time("draft_n_accepted")));
        }
    } else {
        turn["load_s"] = json!(num("load_duration") + facts.load_s);
        turn["prefill_s"] = json!(num("prefill_duration_ttft"));
        turn["decode_s"] = json!(num("decoding_duration"));
        turn["prefill_tps"] = json!(num("prefill_speed_tps"));
        turn["decode_tps"] = json!(num("decoding_speed_tps"));
    }
    Some(turn)
}

/// The context size `/health` reports: `--ctx`, else the chosen model's catalog default.
pub fn context_tokens(ctx: u64, model: Option<&str>, entries: &Entries) -> u64 {
    if ctx > 0 {
        return ctx;
    }
    model
        .and_then(|m| entries.get(m))
        .and_then(|entry| entry.get("default_context_length"))
        .and_then(Value::as_u64)
        .filter(|&n| n > 0)
        .unwrap_or(32768)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    #[test]
    fn usage_sniffer_handles_split_chunks_and_crlf() {
        let stream = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"a\"}}]}\r\n\r\n",
            "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":5}}\r\n\r\ndata: [DONE]\r\n\r\n",
        )
        .as_bytes();
        let mut sniffer = UsageSniffer::default();
        for piece in stream.chunks(7) {
            sniffer.feed(piece);
        }
        assert_eq!(
            sniffer.finish().usage,
            Some(object(json!({"prompt_tokens": 5})))
        );
    }

    #[test]
    fn a_stream_says_that_its_reply_is_done_or_broke_off() {
        let said_done = |stream: &str| {
            let mut sniffer = UsageSniffer::default();
            for piece in stream.as_bytes().chunks(7) {
                sniffer.feed(piece);
            }
            sniffer.said_done()
        };
        let writing = r#"data: {"choices":[{"delta":{"content":"a"},"finish_reason":null}]}"#
            .to_owned()
            + "\n\n";
        let done = r#"data: {"choices":[{"delta":{},"finish_reason": "stop"}]}"#;
        assert!(said_done(&format!("{writing}{done}\n\n")));
        assert!(
            said_done(&format!("{writing}{done}")),
            "no blank line after it"
        );
        assert!(said_done(&format!("{writing}data: [DONE]\n\n")));
        assert!(!said_done(&writing));
        assert!(!said_done(""));
        // a reply about finish reasons
        assert!(!said_done(
            "data: {\"choices\":[{\"delta\":{\"content\":\"\\\"finish_reason\\\":\\\"stop\\\"\"}}]}\n\n"
        ));
    }

    #[test]
    fn usage_sniffer_reads_a_plain_json_reply() {
        let mut sniffer = UsageSniffer::default();
        sniffer.feed(br#"{"choices":[],"usage":"#);
        sniffer.feed(br#"{"completion_tokens":2}}"#);
        assert_eq!(
            sniffer.finish().usage,
            Some(object(json!({"completion_tokens": 2})))
        );
    }

    #[test]
    fn translate_renames_the_page_fields() {
        let out = translate(
            object(json!({
                "enable_thinking": false, "max_completion_tokens": 256, "cache_slot": 2,
                "context_compaction": "auto", "stream": true,
            })),
            Runner::Flm,
        );
        assert_eq!(
            Value::Object(out),
            json!({"think": false, "max_tokens": 256, "stream": true,
                   "stream_options": {"include_usage": true}})
        );
    }

    #[test]
    fn translate_keeps_an_explicit_max_tokens() {
        let out = translate(
            object(json!({"max_tokens": 10, "max_completion_tokens": 99})),
            Runner::Flm,
        );
        assert_eq!(out.get("max_tokens"), Some(&json!(10)));
        assert!(!out.contains_key("max_completion_tokens"));
    }

    #[test]
    fn translate_gives_llama_cpp_thinking_through_its_chat_template() {
        let out = translate(
            object(
                json!({"enable_thinking": true, "chat_template_kwargs": {"x": 1}, "stream": false}),
            ),
            Runner::Llama,
        );
        assert_eq!(
            Value::Object(out),
            json!({"chat_template_kwargs": {"x": 1, "enable_thinking": true}, "stream": false})
        );
    }

    fn facts(model: &Value, runner: Runner) -> TurnFacts<'_> {
        TurnFacts {
            model,
            runner,
            wall_s: 1.5,
            load_s: 2.0,
            first_token_s: None,
        }
    }

    #[test]
    fn turn_record_reads_flm_usage() {
        let measured = Measured {
            usage: Some(object(json!({
                "prompt_tokens": 42, "completion_tokens": "3", "load_duration": 0.5,
                "prompt_tokens_details": {"cached_tokens": 30}, "flm_prefix_cache": {"lookup": "hit"},
            }))),
            ..Measured::default()
        };
        let model = json!("qwen3:0.6b");
        let turn = turn_record(
            &measured,
            &TurnFacts {
                load_s: 0.0,
                ..facts(&model, Runner::Flm)
            },
        )
        .unwrap();
        assert_eq!(turn["runner"], "flm");
        assert_eq!(turn["completion_tokens"], 3);
        assert_eq!(turn["cached_tokens"], 30);
        assert_eq!(turn["load_s"], 0.5);
        assert_eq!(turn["prefix_cache"]["lookup"], "hit");
        assert_eq!(turn["decode_tps"], 0.0);
        assert!(turn.get("draft_tokens").is_none());
    }

    #[test]
    fn turn_record_reads_llama_cpp_timings() {
        let measured = Measured {
            usage: Some(object(json!({"prompt_tokens": 19, "completion_tokens": 6,
                                      "prompt_tokens_details": {"cached_tokens": 14}}))),
            timings: Some(object(json!({
                "cache_n": 14, "prompt_n": 5, "prompt_ms": 180.0, "prompt_per_second": 27.7,
                "predicted_n": 6, "predicted_ms": 340.0, "predicted_per_second": 14.8,
                "draft_n": 10, "draft_n_accepted": 7,
            }))),
            ..Measured::default()
        };
        let model = json!("gemma");
        let turn = turn_record(&measured, &facts(&model, Runner::Llama)).unwrap();
        assert_eq!(turn["runner"], "llama.cpp");
        assert_eq!(turn["prompt_tokens"], 19);
        assert_eq!(turn["cached_tokens"], 14);
        assert_eq!(turn["load_s"], 2.0);
        assert_eq!(turn["prefill_s"], 0.18);
        assert_eq!(turn["decode_s"], 0.34);
        assert_eq!(turn["decode_tps"], 14.8);
        assert_eq!(turn["draft_tokens"], 10);
        assert_eq!(turn["draft_accepted"], 7);
    }

    #[test]
    fn a_remote_turn_is_timed_as_it_streamed() {
        let measured = Measured {
            usage: Some(object(
                json!({"prompt_tokens": 120, "completion_tokens": 40,
                                      "prompt_tokens_details": {"cached_tokens": 20}}),
            )),
            ..Measured::default()
        };
        let model = json!("gpt-4.1");
        let facts = TurnFacts {
            wall_s: 2.5,
            first_token_s: Some(0.5),
            ..facts(&model, Runner::Remote)
        };
        let turn = turn_record(&measured, &facts).unwrap();
        assert_eq!(turn["runner"], "remote");
        assert_eq!(turn["load_s"], 0.0);
        assert_eq!(turn["prefill_s"], 0.5);
        assert_eq!(turn["prefill_tps"], 200.0);
        assert_eq!(turn["decode_s"], 2.0);
        assert_eq!(turn["decode_tps"], 20.0);
    }

    #[test]
    fn a_remote_llama_server_is_timed_by_its_timings() {
        // a reply that only called a tool: no text streamed, but its writing timed
        let measured = Measured {
            usage: Some(object(
                json!({"prompt_tokens": 69382, "completion_tokens": 434,
                                      "prompt_tokens_details": {"cached_tokens": 68243}}),
            )),
            timings: Some(object(json!({
                "cache_n": 68243, "prompt_n": 1139, "prompt_ms": 500.0, "prompt_per_second": 2278.0,
                "predicted_n": 434, "predicted_ms": 3200.0, "predicted_per_second": 135.6,
            }))),
            ..Measured::default()
        };
        let model = json!("qwen");
        let facts = TurnFacts {
            wall_s: 4.95,
            first_token_s: None,
            ..facts(&model, Runner::Remote)
        };
        let turn = turn_record(&measured, &facts).unwrap();
        assert_eq!(turn["runner"], "remote");
        assert_eq!(turn["load_s"], 0.0);
        assert_eq!(turn["prefill_s"], 0.5);
        assert_eq!(turn["prefill_tps"], 2278.0);
        assert_eq!(turn["decode_s"], 3.2);
        assert_eq!(turn["decode_tps"], 135.6);
        assert_eq!(turn["wall_s"], 4.95);
    }

    #[test]
    fn a_tool_call_is_the_reply_writing() {
        let mut sniffer = UsageSniffer::default();
        sniffer.feed(
            b"data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c\",\
              \"function\":{\"name\":\"generate_image\",\"arguments\":\"\"}}]}}]}\n\n",
        );
        assert!(sniffer.finish().first_token.is_none());
        sniffer.feed(
            b"data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\
              \"function\":{\"arguments\":\"{\\\"skill\"}}]}}]}\n\n",
        );
        assert!(sniffer.finish().first_token.is_some());
    }

    #[test]
    fn the_first_token_is_the_first_text_of_the_reply() {
        let mut sniffer = UsageSniffer::default();
        sniffer.feed(
            b"data: {\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":\"\"}}]}\n\n",
        );
        assert!(sniffer.finish().first_token.is_none());
        sniffer.feed(b"data: {\"choices\":[{\"delta\":{\"reasoning\":\"Hm\"}}]}\n\n");
        let first = sniffer.finish().first_token;
        assert!(first.is_some());
        sniffer.feed(b"data: {\"choices\":[{\"delta\":{\"content\":\"Hi\"}}]}\n\n");
        assert_eq!(sniffer.finish().first_token, first);
    }

    #[test]
    fn turn_record_counts_from_timings_without_usage() {
        let measured = Measured {
            usage: None,
            timings: Some(object(
                json!({"cache_n": 4, "prompt_n": 5, "predicted_n": 6}),
            )),
            ..Measured::default()
        };
        let model = json!("gemma");
        let turn = turn_record(&measured, &facts(&model, Runner::Llama)).unwrap();
        assert_eq!(turn["prompt_tokens"], 9);
        assert_eq!(turn["cached_tokens"], 4);
        assert_eq!(turn["completion_tokens"], 6);
        assert_eq!(
            turn_record(&Measured::default(), &facts(&model, Runner::Llama)),
            None
        );
    }

    #[test]
    fn usage_sniffer_keeps_llama_cpp_timings() {
        let mut sniffer = UsageSniffer::default();
        sniffer.feed(
            b"data: {\"choices\":[],\"usage\":{\"prompt_tokens\":5},\"timings\":{\"prompt_n\":5}}\n\n",
        );
        let measured = sniffer.finish();
        assert_eq!(measured.timings, Some(object(json!({"prompt_n": 5}))));
    }
}
