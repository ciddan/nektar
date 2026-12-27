//! A conversation as one file to save: its shown branch as Markdown to read, or as JSON to keep
//! or process, which the page can import again (web/src/lib/import.ts). Both hold the pictures
//! the model was sent. Neither holds the originals kept of attached files, nor the files code
//! wrote: JSON names them, and each can be saved from its message. JSON also has each reply's
//! steps (its searches, and the code it ran with what that printed), its sources and the skills
//! it loaded.

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::conversations::{Conversation, Message, Role, branch};
use super::skill_export::slug;
use super::{Error, Result, Store, now_ms};
use crate::zip::civil_date;

/// What a conversation is exported as.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ExportFormat {
    Markdown,
    Json,
}

impl ExportFormat {
    pub fn mime(self) -> &'static str {
        match self {
            Self::Markdown => "text/markdown; charset=utf-8",
            Self::Json => "application/json",
        }
    }

    fn extension(self) -> &'static str {
        match self {
            Self::Markdown => "md",
            Self::Json => "json",
        }
    }
}

/// A conversation exported: the file, and a name to save it under.
pub struct ConversationExport {
    /// from the title: lower case, words joined by dashes, as `trip-to-kalmar.md`
    pub file_name: String,
    pub text: String,
}

impl Store {
    /// The conversation's shown branch as a file. A reply being written is in it as it was last
    /// saved, a second ago at most.
    pub fn export_conversation(
        &self,
        id: &str,
        format: ExportFormat,
    ) -> Result<ConversationExport> {
        self.not_in_bin(id)?;
        let (conversation, mut messages) = self.conversation(id)?;
        let shown = branch(&mut messages, conversation.leaf.as_deref());
        let text = match format {
            ExportFormat::Markdown => self.as_markdown(&conversation, &shown)?,
            ExportFormat::Json => self.as_json(&conversation, &shown)?,
        };
        Ok(ConversationExport {
            file_name: file_name(&conversation.title, format),
            text,
        })
    }

    fn as_markdown(&self, conversation: &Conversation, shown: &[Message]) -> Result<String> {
        let mut turns = Vec::with_capacity(shown.len());
        for message in shown {
            let who = match message.role {
                Role::User => "You",
                Role::Assistant => "Nektar",
            };
            let mut turn = format!("**{who}**\n\n");
            let docs = list(&message.body, "docs");
            for doc in docs {
                let name = doc["name"].as_str().unwrap_or_default();
                turn.push_str(&format!("_Attached: {name}_\n"));
            }
            if !docs.is_empty() {
                turn.push('\n');
            }
            for picture in self.pictures_of(message)? {
                turn.push_str(&format!("![Attached picture]({picture})\n\n"));
            }
            turn.push_str(&message.content);
            turns.push(turn);
        }
        let turns = turns.join("\n\n---\n\n");
        Ok(format!("# {}\n\n{turns}\n", conversation.title))
    }

    fn as_json(&self, conversation: &Conversation, shown: &[Message]) -> Result<String> {
        let messages = shown
            .iter()
            .map(|message| self.message_as_json(message))
            .collect::<Result<Vec<_>>>()?;
        let prompt = match &conversation.prompt_id {
            None => None,
            Some(id) => self.prompts()?.into_iter().find(|prompt| prompt.id == *id),
        };
        let prompt = prompt.map(|prompt| {
            let name = match prompt.name.trim() {
                "" => "Untitled prompt",
                name => name,
            };
            json!({"name": name, "text": prompt.text})
        });
        let mut body = json!({
            "title": conversation.title,
            // the model chosen now: a conversation doesn't keep one
            "model": self.settings()?.get("model"),
            "systemPrompt": prompt,
        });
        if let Some(reasoning) = conversation.reasoning {
            body["reasoning"] = json!(reasoning);
        }
        body["exported"] = json!(iso_time(now_ms()));
        body["messages"] = json!(messages);
        Ok(serde_json::to_string_pretty(&body)? + "\n")
    }

    fn message_as_json(&self, message: &Message) -> Result<Value> {
        let body = &message.body;
        let mut out = json!({"role": message.role, "content": message.content});
        if let Some(reasoning) = body.get("reasoning").and_then(Value::as_str)
            && !reasoning.is_empty()
        {
            out["reasoning"] = json!(reasoning);
        }
        let docs = list(body, "docs");
        if !docs.is_empty() {
            out["documents"] = only(docs, &["name", "pages", "text"]);
        }
        let pictures = self.pictures_of(message)?;
        if !pictures.is_empty() {
            out["images"] = json!(pictures);
        }
        // named only: the files themselves stay on this machine
        let files = list(body, "files");
        if !files.is_empty() {
            out["files"] = only(files, &["name", "mime", "size"]);
        }
        for field in ["steps", "sources", "skills"] {
            let records = list(body, field);
            if !records.is_empty() {
                out[field] = json!(records);
            }
        }
        Ok(out)
    }

    /// The message's pictures, each as a data URL.
    fn pictures_of(&self, message: &Message) -> Result<Vec<String>> {
        list(&message.body, "images")
            .iter()
            .filter_map(Value::as_str)
            .map(|hash| {
                let (mime, bytes) = self.attachment(hash).map_err(|error| match error {
                    Error::Missing(_) => {
                        Error::Missing("A picture of the conversation is missing.")
                    }
                    other => other,
                })?;
                Ok(format!(
                    "data:{mime};base64,{}",
                    BASE64_STANDARD.encode(bytes)
                ))
            })
            .collect()
    }
}

/// The list a message has under `field`; empty when it has none.
fn list<'a>(body: &'a Map<String, Value>, field: &str) -> &'a [Value] {
    body.get(field)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// Each record with these of its fields alone, those it has.
fn only(records: &[Value], fields: &[&str]) -> Value {
    records
        .iter()
        .map(|record| {
            fields
                .iter()
                .filter_map(|&field| Some((field.to_owned(), record.get(field)?.clone())))
                .collect::<Map<_, _>>()
        })
        .map(Value::Object)
        .collect()
}

fn file_name(title: &str, format: ExportFormat) -> String {
    let slug = slug(title, char::is_alphanumeric);
    let name = if slug.is_empty() {
        "conversation"
    } else {
        &slug
    };
    format!("{name}.{}", format.extension())
}

/// A time in milliseconds since 1970 as ISO 8601 has it, in UTC: `2026-12-25T09:30:00.000Z`.
pub fn iso_time(millis: i64) -> String {
    let seconds = millis.div_euclid(1000);
    let (year, month, day) = civil_date(seconds.div_euclid(86_400));
    let of_day = seconds.rem_euclid(86_400);
    let (hour, minute, second) = (of_day / 3600, of_day % 3600 / 60, of_day % 60);
    let millis = millis.rem_euclid(1000);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_export_is_named_after_the_title() {
        let name = |title| file_name(title, ExportFormat::Markdown);
        assert_eq!(name("Trip to Kalmar, 2027!"), "trip-to-kalmar-2027.md");
        assert_eq!(name("Größe & Co."), "größe-co.md");
        assert_eq!(name("../../etc/passwd"), "etc-passwd.md");
        assert_eq!(name("?!"), "conversation.md");
        assert_eq!(file_name("a", ExportFormat::Json), "a.json");
    }

    #[test]
    fn a_time_is_written_as_the_page_wrote_it() {
        assert_eq!(iso_time(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso_time(951_782_400_000), "2000-02-29T00:00:00.000Z");
        assert_eq!(iso_time(1_797_083_131_042), "2026-12-12T13:45:31.042Z");
    }
}
