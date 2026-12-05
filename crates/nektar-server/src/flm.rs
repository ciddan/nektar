//! What nektar adds between the page and FastFlowLM's `flm serve`.
//!
//! FLM 1.0.14 speaks the OpenAI API but names a few request fields differently, lists every
//! catalog model whether it is installed or not, and has no `/health` or `/profile`. This module
//! closes those gaps:
//!
//! - [`translate`]: a chat request in the names FLM reads, with usage always requested
//! - [`filter_models`]: `/v1/models` narrowed to installed models
//! - [`UsageSniffer`]: FLM's usage object, found in a reply as it passes
//! - [`Activity`]: the requests in flight and finished, and one record per turn for `/profile`

use std::collections::{HashSet, VecDeque};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};

use crate::catalog::{Catalog, Entries};
use crate::json::{is_truthy, number};

/// Turns kept for `/profile`.
const MAX_TURNS: usize = 200;

/// Fields of colibri's engine that the page may still send and FLM doesn't know.
const PAGE_ONLY_FIELDS: [&str; 2] = ["cache_slot", "context_compaction"];

/// The page's chat request in the names FLM reads: `enable_thinking` is FLM's `think`,
/// `max_completion_tokens` its `max_tokens`. A streamed reply always ends with usage, which
/// `/profile` is made of.
pub fn translate(mut request: Map<String, Value>) -> Map<String, Value> {
    if let Some(thinking) = request.remove("enable_thinking") {
        request.insert("think".into(), Value::Bool(is_truthy(&thinking)));
    }
    if let Some(limit) = request.remove("max_completion_tokens") {
        request.entry("max_tokens").or_insert(limit);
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

/// Fed a reply's bytes as they pass; finds the last usage object, in an SSE stream's
/// `data: {...}` events or, for a reply that isn't a stream, in its whole JSON body.
#[derive(Default)]
pub struct UsageSniffer {
    usage: Option<Map<String, Value>>,
    /// the stream since the last complete event, carriage returns left out
    pending: Vec<u8>,
    /// the reply from its start, in case it is plain JSON
    plain: Vec<u8>,
    is_stream: bool,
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
            if !data.windows(7).any(|w| w == b"\"usage\"") {
                continue;
            }
            if let Some(usage) = usage_in(data) {
                self.usage = Some(usage);
            }
        }
    }

    /// The usage found, once the reply has ended.
    pub fn finish(&mut self) -> Option<Map<String, Value>> {
        if !self.pending.iter().all(u8::is_ascii_whitespace) {
            let rest = std::mem::take(&mut self.pending);
            self.read_event(&rest);
        }
        if !self.is_stream && self.usage.is_none() && !self.plain.is_empty() {
            self.usage = usage_in(&self.plain);
        }
        self.usage.clone()
    }
}

/// The non-empty `usage` object of a JSON object.
fn usage_in(json: &[u8]) -> Option<Map<String, Value>> {
    let value: Value = serde_json::from_slice(json.trim_ascii()).ok()?;
    match value.get("usage")? {
        Value::Object(usage) if !usage.is_empty() => Some(usage.clone()),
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
    active: u64,
    completed: u64,
    failed: u64,
    cancelled: u64,
    turns: VecDeque<Value>,
}

impl Activity {
    pub fn begin(&self, model: Option<&str>) {
        let mut state = self.state.lock().unwrap();
        if let Some(model) = model.filter(|m| !m.is_empty()) {
            state.model = Some(model.to_owned());
        }
        state.active += 1;
    }

    pub fn end(
        &self,
        outcome: Outcome,
        usage: Option<&Map<String, Value>>,
        wall_s: f64,
        model: &Value,
    ) {
        let mut state = self.state.lock().unwrap();
        state.active -= 1;
        match outcome {
            Outcome::Completed => state.completed += 1,
            Outcome::Failed => state.failed += 1,
            Outcome::Cancelled => state.cancelled += 1,
        }
        if let Some(usage) = usage {
            state.turns.push_back(turn_record(usage, wall_s, model));
            if state.turns.len() > MAX_TURNS {
                state.turns.pop_front();
            }
        }
    }

    pub fn turns(&self) -> Vec<Value> {
        self.state.lock().unwrap().turns.iter().cloned().collect()
    }

    /// The last model asked for.
    pub fn model(&self) -> Option<String> {
        self.state.lock().unwrap().model.clone()
    }

    /// `/health`'s scheduler: FLM serves one request at a time and queues none.
    pub fn scheduler(&self) -> Value {
        let state = self.state.lock().unwrap();
        json!({
            "active": state.active, "queued": 0, "capacity": 1, "max_queue": 0,
            "completed": state.completed, "failed": state.failed, "cancelled": state.cancelled,
        })
    }
}

/// One `/profile` turn from FLM's usage object; its durations are in seconds.
pub fn turn_record(usage: &Map<String, Value>, wall_s: f64, model: &Value) -> Value {
    let num = |key: &str| number(usage.get(key));
    let cached = match usage.get("prompt_tokens_details") {
        Some(Value::Object(details)) => number(details.get("cached_tokens")) as u64,
        _ => 0,
    };
    let prefix_cache = usage
        .get("flm_prefix_cache")
        .filter(|v| v.is_object())
        .cloned();
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    json!({
        "at": at,
        "model": model,
        "prompt_tokens": num("prompt_tokens") as u64,
        "completion_tokens": num("completion_tokens") as u64,
        "wall_s": wall_s,
        "load_s": num("load_duration"),
        "prefill_s": num("prefill_duration_ttft"),
        "decode_s": num("decoding_duration"),
        "prefill_tps": num("prefill_speed_tps"),
        "decode_tps": num("decoding_speed_tps"),
        "cached_tokens": cached,
        "prefix_cache": prefix_cache,
    })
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
        assert_eq!(sniffer.finish(), Some(object(json!({"prompt_tokens": 5}))));
    }

    #[test]
    fn usage_sniffer_reads_a_plain_json_reply() {
        let mut sniffer = UsageSniffer::default();
        sniffer.feed(br#"{"choices":[],"usage":"#);
        sniffer.feed(br#"{"completion_tokens":2}}"#);
        assert_eq!(
            sniffer.finish(),
            Some(object(json!({"completion_tokens": 2})))
        );
    }

    #[test]
    fn translate_renames_the_page_fields() {
        let out = translate(object(json!({
            "enable_thinking": false, "max_completion_tokens": 256, "cache_slot": 2,
            "context_compaction": "auto", "stream": true,
        })));
        assert_eq!(
            Value::Object(out),
            json!({"think": false, "max_tokens": 256, "stream": true,
                   "stream_options": {"include_usage": true}})
        );
    }

    #[test]
    fn translate_keeps_an_explicit_max_tokens() {
        let out = translate(object(
            json!({"max_tokens": 10, "max_completion_tokens": 99}),
        ));
        assert_eq!(out.get("max_tokens"), Some(&json!(10)));
        assert!(!out.contains_key("max_completion_tokens"));
    }

    #[test]
    fn turn_record_reads_flm_usage() {
        let usage = object(json!({
            "prompt_tokens": 42, "completion_tokens": "3", "load_duration": 0.5,
            "prompt_tokens_details": {"cached_tokens": 30}, "flm_prefix_cache": {"lookup": "hit"},
        }));
        let turn = turn_record(&usage, 1.5, &json!("qwen3:0.6b"));
        assert_eq!(turn["completion_tokens"], 3);
        assert_eq!(turn["cached_tokens"], 30);
        assert_eq!(turn["load_s"], 0.5);
        assert_eq!(turn["prefix_cache"]["lookup"], "hit");
        assert_eq!(turn["decode_tps"], 0.0);
    }
}
