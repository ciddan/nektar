//! What a chat request's prompt is made of, for the Monitor's breakdown of the context: a guess at
//! the tokens of each part, from its size. The model counts only the whole prompt, so the page
//! scales these guesses to its count.
//!
//! The parts:
//! - `system`: the system prompt the conversation chose;
//! - `memories`: those the conversation is given;
//! - `tools`: the tools the model is offered, and the instructions that go with them;
//! - `skills`: the skills loaded, in the conversation and before its summary, and their files read;
//! - `messages`: what the user wrote and the model answered, and the summary of earlier ones;
//! - `files`: the documents and pictures attached;
//! - `results`: the searches, pages read and code run, and what they gave back.
//!
//! A turn says what of its request's system message isn't the conversation's prompt, beside the
//! request (`chat::Own`'s `split`). A request without it, as each from outside is, has a system
//! message that is all system prompt.

use std::collections::HashMap;

use axum::http::{HeaderMap, HeaderValue, Method, header};
use bytes::Bytes;
use serde_json::{Map, Value, json};

use crate::App;
use crate::runner::Runner;

use crate::turns::context::guess_tokens;
use crate::turns::request::{SKILL_FILE_TOOL, SKILL_TOOL};

/// About what a picture takes, where the model hasn't counted (as in turns::context).
const PICTURE_TOKENS: u64 = 768;

/// How a message with documents starts, as turns::request writes it.
const DOCUMENT_START: &str = "Attached document \"";
/// What parts the documents from the user's text.
const DOCUMENTS_END: &str = "\n\n---\n\n";

/// The parts, in the order the page shows them.
const PARTS: [&str; 7] = [
    "system", "memories", "tools", "skills", "messages", "files", "results",
];
const SYSTEM: usize = 0;
const MEMORIES: usize = 1;
const TOOLS: usize = 2;
const SKILLS: usize = 3;
const MESSAGES: usize = 4;
const FILES: usize = 5;
const RESULTS: usize = 6;

/// A request's prompt, sorted into its parts: the texts of each, and the pictures attached.
#[derive(Default)]
pub struct Prompt {
    texts: [Vec<String>; 7],
    pictures: u64,
}

impl Prompt {
    /// The prompt of `request`; `split`: what its system message holds besides the system
    /// prompt, as `memories`, `summary`, `skills` and `instructions`, each as its text.
    pub fn of(request: &Map<String, Value>, split: Option<&Value>) -> Self {
        let mut prompt = Prompt::default();
        if let Some(tools) = request.get("tools").filter(|tools| !tools.is_null()) {
            prompt.add(TOOLS, tools.to_string());
        }
        let messages = request
            .get("messages")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        // the tool each call was to, by its id, for the answers to it
        let mut called: HashMap<&str, &str> = HashMap::new();
        for m in messages {
            match m["role"].as_str() {
                Some("system" | "developer") => prompt.system(text_of(&m["content"]), split),
                Some("tool") => {
                    let tool = m["tool_call_id"]
                        .as_str()
                        .and_then(|id| called.get(id).copied())
                        .or(m["name"].as_str())
                        .unwrap_or("");
                    prompt.add(tool_part(tool), text_of(&m["content"]));
                }
                role => {
                    prompt.content(&m["content"], role == Some("user"));
                    if let Some(reasoning) = m["reasoning_content"].as_str() {
                        prompt.add(MESSAGES, reasoning.to_owned());
                    }
                    for call in m["tool_calls"].as_array().into_iter().flatten() {
                        let tool = call["function"]["name"].as_str().unwrap_or("");
                        if let Some(id) = call["id"].as_str() {
                            called.insert(id, tool);
                        }
                        let arguments = text_of(&call["function"]["arguments"]);
                        prompt.add(tool_part(tool), tool.to_owned() + &arguments);
                    }
                }
            }
        }
        prompt
    }

    /// A guess at each part's tokens, from its size.
    pub fn guess(&self) -> Value {
        self.parts(|part, texts| {
            let pictures = if part == FILES {
                self.pictures * PICTURE_TOKENS
            } else {
                0
            };
            texts.iter().map(|text| guess_tokens(text)).sum::<u64>() + pictures
        })
    }

    /// Each part's text, joined, for a tokenizer to count; the pictures aren't in them.
    pub fn texts(&self) -> impl Iterator<Item = (&'static str, String)> + '_ {
        PARTS
            .iter()
            .zip(&self.texts)
            .map(|(name, texts)| (*name, texts.join("\n")))
    }

    /// How many pictures the prompt has.
    pub fn pictures(&self) -> u64 {
        self.pictures
    }

    fn parts(&self, tokens: impl Fn(usize, &[String]) -> u64) -> Value {
        let parts: Map<String, Value> = PARTS
            .iter()
            .enumerate()
            .map(|(i, name)| ((*name).to_owned(), json!(tokens(i, &self.texts[i]))))
            .collect();
        Value::Object(parts)
    }

    fn add(&mut self, part: usize, text: String) {
        if !text.is_empty() {
            self.texts[part].push(text);
        }
    }

    /// A system message: the system prompt, but for what `split` says is something else.
    fn system(&mut self, mut text: String, split: Option<&Value>) {
        for (key, part) in [
            ("memories", MEMORIES),
            ("summary", MESSAGES),
            ("skills", SKILLS),
            ("instructions", TOOLS),
        ] {
            let Some(piece) = split.and_then(|split| split[key].as_str()) else {
                continue;
            };
            if !piece.is_empty() && text.contains(piece) {
                text = text.replacen(piece, "", 1);
                self.add(part, piece.to_owned());
            }
        }
        self.add(SYSTEM, text.trim().to_owned());
    }

    /// A user or assistant message's content: its text, the documents before a user's, and its
    /// pictures.
    fn content(&mut self, content: &Value, user: bool) {
        let texts: Vec<String> = match content {
            Value::String(text) => vec![text.clone()],
            Value::Array(pieces) => pieces
                .iter()
                .filter_map(|piece| match piece["type"].as_str() {
                    Some("text") => piece["text"].as_str().map(str::to_owned),
                    Some("image_url") => {
                        self.pictures += 1;
                        None
                    }
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        for text in texts {
            match text.rsplit_once(DOCUMENTS_END) {
                Some((documents, typed)) if user && text.starts_with(DOCUMENT_START) => {
                    self.add(FILES, documents.to_owned());
                    self.add(MESSAGES, typed.to_owned());
                }
                _ => self.add(MESSAGES, text),
            }
        }
    }
}

/// A llama.cpp turn's prompt, kept until the Monitor asks for it: only the latest is, and it's
/// counted once (see [`count`]).
pub struct Uncounted {
    /// the turn's id in `/profile`
    pub id: u64,
    pub model: String,
    /// the credential its request went with
    pub auth: Option<String>,
    pub prompt: Prompt,
    /// with pictures: the request as llama.cpp got it, without them (see [`without_pictures`])
    pub without_pictures: Option<Value>,
}

/// The fields `/profile` gives a turn whose prompt `model`'s tokenizer counted, asked of the
/// llama.cpp router; none when it doesn't answer, as when the model has left memory since.
///
/// `parts`: each part's tokens, `parts_counted`, and `pictures`: how many there were. The
/// tokenizer can't count pictures: with some, the router counts the request again without them,
/// template and all (`text_tokens`), so the page can tell the pictures from the template.
pub async fn count(app: &App, turn: &Uncounted) -> Option<Map<String, Value>> {
    let ask = |path: &'static str, body: Value| async move {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        let reply = app
            .upstream_for(Runner::Llama)
            .send(
                Method::POST,
                path,
                &headers,
                Bytes::from(body.to_string()),
                turn.auth.clone(),
            )
            .await
            .ok()?;
        if !reply.status().is_success() {
            return None;
        }
        serde_json::from_slice::<Value>(&reply.bytes().await.ok()?).ok()
    };
    let mut parts = Map::new();
    for (name, text) in turn.prompt.texts() {
        let tokens = if text.is_empty() {
            0
        } else {
            let body = json!({"model": turn.model, "content": text, "add_special": false});
            ask("/tokenize", body).await?["tokens"].as_array()?.len() as u64
        };
        parts.insert(name.to_owned(), json!(tokens));
    }
    let mut fields = Map::new();
    fields.insert("parts".into(), Value::Object(parts));
    fields.insert("parts_counted".into(), json!(true));
    fields.insert("pictures".into(), json!(turn.prompt.pictures()));
    if let Some(request) = &turn.without_pictures {
        let counted = ask(INPUT_TOKENS, request.clone()).await;
        if let Some(tokens) = counted.and_then(|c| c["input_tokens"].as_u64()) {
            fields.insert("text_tokens".into(), json!(tokens));
        }
    }
    Some(fields)
}

/// Where llama.cpp counts a chat request's prompt, its template applied, without answering it.
const INPUT_TOKENS: &str = "/v1/chat/completions/input_tokens";

/// A chat request as llama.cpp got it, `request`, without its pictures, and not streamed: to
/// count the rest of its prompt.
pub fn without_pictures(request: &Map<String, Value>) -> Value {
    let mut request = request.clone();
    for field in ["stream", "stream_options"] {
        request.remove(field);
    }
    let messages = request.get_mut("messages").and_then(Value::as_array_mut);
    for m in messages.into_iter().flatten() {
        if let Some(pieces) = m["content"].as_array_mut() {
            pieces.retain(|piece| piece["type"] != "image_url");
        }
    }
    Value::Object(request)
}

/// The part a call to `tool`, and its answer, belong to: loading a skill and reading its files
/// are the skill's.
fn tool_part(tool: &str) -> usize {
    if tool == SKILL_TOOL || tool == SKILL_FILE_TOOL {
        SKILLS
    } else {
        RESULTS
    }
}

/// A content or arguments value as text: itself if a string, the text of its pieces if a list.
fn text_of(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(pieces) => pieces
            .iter()
            .filter_map(|piece| piece["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// the field the tests say a request's split in
    const SYSTEM_SPLIT: &str = "split";

    fn parts(request: Value) -> Value {
        let mut request = request.as_object().unwrap().clone();
        let split = request.remove(SYSTEM_SPLIT);
        Prompt::of(&request, split.as_ref()).guess()
    }

    #[test]
    fn each_part_of_a_turn_is_counted_where_it_belongs() {
        let instructions = "i".repeat(30);
        let summary = "s".repeat(60);
        let request = json!({
            "messages": [
                {"role": "system", "content": format!("{}\n\n{summary}\n\n{instructions}", "p".repeat(90))},
                {"role": "user", "content": [
                    {"type": "text", "text": format!("Attached document \"a.txt\":\n\n{}\n\n---\n\nRead it", "d".repeat(300))},
                    {"type": "image_url", "image_url": {"url": "data:image/png;base64,AAAA"}},
                ]},
                {"role": "assistant", "content": "", "tool_calls": [
                    {"id": "1", "type": "function", "function": {"name": "use_skill", "arguments": "{\"name\":\"X\"}"}},
                    {"id": "2", "type": "function", "function": {"name": "run", "arguments": "{\"code\":\"print(1)\"}"}},
                ]},
                {"role": "tool", "tool_call_id": "1", "content": "k".repeat(150)},
                {"role": "tool", "tool_call_id": "2", "content": "o".repeat(30)},
                {"role": "assistant", "content": "a".repeat(30), "reasoning_content": "r".repeat(30)},
            ],
            "tools": [{"type": "function", "function": {"name": "run"}}],
            SYSTEM_SPLIT: {"summary": summary, "skills": "", "instructions": instructions},
        });
        let got = parts(request);
        // the system message less its summary and the tools' instructions
        assert_eq!(got["system"], 30);
        assert_eq!(got["messages"], 20 + 3 + 10 + 10);
        let documents = format!("Attached document \"a.txt\":\n\n{}", "d".repeat(300));
        assert_eq!(got["files"], guess_tokens(&documents) + PICTURE_TOKENS);
        assert_eq!(
            got["skills"],
            50 + guess_tokens("use_skill{\"name\":\"X\"}")
        );
        assert_eq!(
            got["results"],
            10 + guess_tokens("run{\"code\":\"print(1)\"}")
        );
        assert!(got["tools"].as_u64().unwrap() > 10);
    }

    #[test]
    fn each_parts_text_is_there_for_a_tokenizer_but_the_pictures() {
        let request = json!({"messages": [
            {"role": "system", "content": "Be brief.\n\nToday is Monday."},
            {"role": "user", "content": [
                {"type": "text", "text": "Hi"},
                {"type": "image_url", "image_url": {"url": "data:image/png;base64,AAAA"}},
            ]},
            {"role": "assistant", "content": "Hello"},
        ]});
        let mut request = request.as_object().unwrap().clone();
        let split = json!({"summary": "", "skills": "", "instructions": "Today is Monday."});
        let prompt = Prompt::of(&request, Some(&split));
        let texts: HashMap<_, _> = prompt.texts().collect();
        assert_eq!(texts["system"], "Be brief.");
        assert_eq!(texts["tools"], "Today is Monday.");
        assert_eq!(texts["messages"], "Hi\nHello");
        assert_eq!(texts["files"], "");
        assert_eq!(prompt.pictures(), 1);
        request.remove("messages");
        assert!(
            Prompt::of(&request, None)
                .texts()
                .all(|(_, text)| text.is_empty())
        );
    }

    #[test]
    fn a_request_of_the_pages_own_is_all_system_prompt_and_messages() {
        let got = parts(json!({"messages": [
            {"role": "system", "content": "p".repeat(30)},
            {"role": "user", "content": "u".repeat(30)},
        ]}));
        assert_eq!(
            got,
            json!({"system": 10, "memories": 0, "tools": 0, "skills": 0, "messages": 10, "files": 0, "results": 0})
        );
    }
}
