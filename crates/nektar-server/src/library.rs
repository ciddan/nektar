//! The models the local FastFlowLM installation has, as its `flm` command reports them.
//!
//! `flm list --json --filter all` says, per catalog model, whether it is installed and ready.
//! That is more reliable than looking at the files (a download in progress leaves some behind),
//! so the chat's model picker uses it whenever the command runs.

use std::collections::HashSet;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Map, Value};
use tokio::process::Command;
use tokio::sync::Mutex;

/// How long an answer from `flm list` is reused.
const LIST_TTL: Duration = Duration::from_secs(5);
/// How long the `flm` command may take to answer.
const CLI_TIMEOUT: Duration = Duration::from_secs(4);

/// The `flm list` rows, by tag.
pub type Inventory = Map<String, Value>;

pub struct ModelLibrary {
    executable: String,
    cache: Mutex<Cache>,
}

struct Cache {
    expires: Instant,
    version: Option<String>,
    inventory: Result<Arc<Inventory>, String>,
}

impl ModelLibrary {
    pub fn new(executable: impl Into<String>) -> Self {
        let cache = Cache {
            expires: Instant::now(),
            version: None,
            inventory: Err(String::new()),
        };
        Self {
            executable: executable.into(),
            cache: Mutex::new(cache),
        }
    }

    /// The models `flm list` reports, or why it couldn't. One answer serves every caller for a
    /// few seconds.
    pub async fn inventory(&self) -> Result<Arc<Inventory>, String> {
        let mut cache = self.cache.lock().await;
        if Instant::now() < cache.expires {
            return cache.inventory.clone();
        }
        let read = async {
            let version = self.run(&["version"]).await?;
            let list = self.run(&["list", "--json", "--filter", "all"]).await?;
            Ok::<_, String>((version, parse_list(&list)?))
        };
        cache.inventory = match read.await {
            Ok((version, inventory)) => {
                cache.version = Some(version);
                Ok(Arc::new(inventory))
            }
            Err(error) => Err(format!(
                "Could not read the FastFlowLM catalog with {}: {error}",
                self.executable
            )),
        };
        cache.expires = Instant::now() + LIST_TTL;
        cache.inventory.clone()
    }

    /// The tags `flm list` reports installed, or None when it can't say.
    pub async fn ready_models(&self) -> Option<HashSet<String>> {
        let inventory = self.inventory().await.ok()?;
        let ready = inventory
            .iter()
            .filter(|(_, row)| row.get("installed") == Some(&Value::Bool(true)))
            .map(|(tag, _)| tag.clone())
            .collect();
        Some(ready)
    }

    /// Runs `flm ARGS` and returns what it printed.
    async fn run(&self, args: &[&str]) -> Result<String, String> {
        let command = Command::new(&self.executable)
            .args(args)
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output();
        let output = match tokio::time::timeout(CLI_TIMEOUT, command).await {
            Ok(Ok(output)) => output,
            Ok(Err(error)) => return Err(error.to_string()),
            Err(_) => {
                return Err(format!(
                    "{} did not answer within {CLI_TIMEOUT:?}",
                    args.join(" ")
                ));
            }
        };
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if output.status.success() {
            return Ok(stdout);
        }
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        let detail = if stderr.is_empty() { stdout } else { stderr };
        let detail = tail(&detail, 500);
        let code = output
            .status
            .code()
            .map_or("by a signal".to_owned(), |c| c.to_string());
        let mut message = format!("{} exited {code}", args.join(" "));
        if !detail.is_empty() {
            message += &format!(": {detail}");
        }
        Err(message)
    }
}

/// `flm list --json`'s rows by tag; each must name its tag and say whether it is installed.
fn parse_list(output: &str) -> Result<Inventory, String> {
    let data: Value = serde_json::from_str(output).map_err(|e| e.to_string())?;
    let rows = data
        .get("models")
        .and_then(Value::as_array)
        .ok_or("the CLI did not return a model list")?;
    let mut inventory = Inventory::new();
    for row in rows {
        let tag = row
            .get("model")
            .or_else(|| row.get("name"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if tag.is_empty() || !row.get("installed").is_some_and(Value::is_boolean) {
            return Err("the CLI returned an invalid model entry".into());
        }
        inventory.insert(tag.to_owned(), row.clone());
    }
    Ok(inventory)
}

/// The last `max` characters of `text`.
fn tail(text: &str, max: usize) -> &str {
    let skip = text.chars().count().saturating_sub(max);
    text.char_indices()
        .nth(skip)
        .map_or("", |(at, _)| &text[at..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_row_needs_a_tag_and_its_state() {
        let good = r#"{"models": [{"name": "a:1b", "model": "a:1b", "installed": true}]}"#;
        assert!(parse_list(good).unwrap().contains_key("a:1b"));
        assert!(parse_list(r#"{"models": [{"name": "a:1b"}]}"#).is_err());
        assert!(parse_list("not json").is_err());
    }

    #[test]
    fn tail_counts_characters() {
        assert_eq!(tail("héllo", 3), "llo");
        assert_eq!(tail("hi", 5), "hi");
    }
}
