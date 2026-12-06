//! The settings nektar starts `flm serve` with. They live in nektar's config file
//! (`~/.config/nektar/config.toml`), in its `[flm_serve]` table:
//!
//! ```toml
//! [flm_serve]
//! start = true                       # start flm serve with nektar, when it isn't running
//! model = "qwen3:0.6b"               # load this model at start; absent: FLM loads one on the first chat
//! ctx_len = 32768                    # --ctx-len; absent: the model's own
//! power_mode = "balanced"            # --pmode; absent: FLM's default, performance
//! extra_args = "--prefix-slots 16"   # any other options, as a shell would split them
//! ```
//!
//! Saving rewrites only that table, so the file's other tables and comments stay.

use std::fs;
use std::io;
use std::path::Path;

use serde::Serialize;
use serde_json::Value;
use toml_edit::{DocumentMut, Item, value};

/// FLM's power modes (`--pmode`).
pub const POWER_MODES: [&str; 4] = ["powersaver", "balanced", "performance", "turbo"];
/// The largest context length nektar passes on.
const MAX_CTX_LEN: u32 = 1 << 20;
const TABLE: &str = "flm_serve";
const KEYS: [&str; 5] = ["start", "model", "ctx_len", "power_mode", "extra_args"];

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ServeSettings {
    /// start flm serve with nektar, when it isn't running
    pub start: bool,
    /// the model to load at start; none: FLM loads one on the first chat
    pub model: Option<String>,
    /// `--ctx-len`; none: the model's own
    pub ctx_len: Option<u32>,
    /// `--pmode`; none: FLM's default
    pub power_mode: Option<String>,
    /// any other options for flm serve, as a shell would split them
    pub extra_args: String,
}

impl Default for ServeSettings {
    fn default() -> Self {
        Self {
            start: true,
            model: None,
            ctx_len: None,
            power_mode: None,
            extra_args: String::new(),
        }
    }
}

impl ServeSettings {
    /// The settings the page sent, checked. A field left out keeps its default; `null` or an
    /// empty string means none.
    pub fn from_json(json: &Value) -> Result<Self, String> {
        let Some(fields) = json.as_object() else {
            return Err("Expected the settings as a JSON object.".into());
        };
        let text = |key: &str| match fields.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.trim().to_owned()).filter(|s| !s.is_empty())),
            Some(_) => Err(format!("{key} must be text")),
        };
        let start = match fields.get("start") {
            None => true,
            Some(Value::Bool(start)) => *start,
            Some(_) => return Err("start must be true or false".into()),
        };
        let ctx_len = match fields.get("ctx_len") {
            None | Some(Value::Null) => None,
            Some(number) => Some(
                number
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or("ctx_len must be a whole number")?,
            ),
        };
        let settings = Self {
            start,
            model: text("model")?,
            ctx_len,
            power_mode: text("power_mode")?,
            extra_args: text("extra_args")?.unwrap_or_default(),
        };
        settings.check()?;
        Ok(settings)
    }

    /// Whether the settings make sense; if not, why not.
    pub fn check(&self) -> Result<(), String> {
        if let Some(model) = &self.model
            && (model.starts_with('-') || model.contains(char::is_whitespace))
        {
            return Err(format!("{model:?} is not a model name"));
        }
        if let Some(ctx_len) = self.ctx_len
            && !(1..=MAX_CTX_LEN).contains(&ctx_len)
        {
            return Err(format!(
                "The context length must be between 1 and {MAX_CTX_LEN}."
            ));
        }
        if let Some(mode) = &self.power_mode
            && !POWER_MODES.contains(&mode.as_str())
        {
            return Err(format!(
                "{mode:?} is not a power mode: {}",
                POWER_MODES.join(", ")
            ));
        }
        self.extra_words()?;
        Ok(())
    }

    /// The extra arguments, split as a shell would. Options nektar sets itself (the port, and
    /// those the settings have fields for) aren't allowed.
    fn extra_words(&self) -> Result<Vec<String>, String> {
        let words = shell_words::split(&self.extra_args)
            .map_err(|_| "The extra arguments have an unclosed quote.".to_owned())?;
        for word in &words {
            let option = word.split('=').next().unwrap_or_default();
            let field = match option {
                "-p" | "--port" => "Nektar sets the port, from FLM's address",
                "-c" | "--ctx-len" => "Set the context length above instead",
                "--pmode" => "Set the power mode above instead",
                _ => continue,
            };
            return Err(format!("{option} can't be an extra argument. {field}."));
        }
        Ok(words)
    }

    /// The `flm` command's arguments for flm serve on `port`.
    pub fn args(&self, port: u16) -> Vec<String> {
        let mut args = vec!["serve".to_owned()];
        args.extend(self.model.clone());
        args.extend(["--port".to_owned(), port.to_string()]);
        if let Some(ctx_len) = self.ctx_len {
            args.extend(["--ctx-len".to_owned(), ctx_len.to_string()]);
        }
        if let Some(mode) = &self.power_mode {
            args.extend(["--pmode".to_owned(), mode.clone()]);
        }
        // checked when the settings were read
        args.extend(self.extra_words().unwrap_or_default());
        args
    }
}

/// The settings in the config file at `path`; the defaults while there is none.
pub fn read(path: &Path) -> Result<ServeSettings, String> {
    let Some(doc) = read_document(path)? else {
        return Ok(ServeSettings::default());
    };
    let Some(table) = doc.get(TABLE) else {
        return Ok(ServeSettings::default());
    };
    let wrong = |key: &str, kind: &str| format!("{}: {TABLE}.{key} must be {kind}", path.display());
    let table = table
        .as_table_like()
        .ok_or_else(|| format!("{}: {TABLE} must be a table", path.display()))?;
    let text = |key: &str| match table.get(key) {
        None => Ok(None),
        Some(item) => item
            .as_str()
            .map(|s| Some(s.trim().to_owned()).filter(|s| !s.is_empty()))
            .ok_or_else(|| wrong(key, "text")),
    };
    let start = match table.get("start") {
        None => true,
        Some(item) => item
            .as_bool()
            .ok_or_else(|| wrong("start", "true or false"))?,
    };
    let ctx_len = match table.get("ctx_len") {
        None => None,
        Some(item) => Some(
            item.as_integer()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| wrong("ctx_len", "a whole number"))?,
        ),
    };
    let settings = ServeSettings {
        start,
        model: text("model")?,
        ctx_len,
        power_mode: text("power_mode")?,
        extra_args: text("extra_args")?.unwrap_or_default(),
    };
    settings
        .check()
        .map_err(|why| format!("{}: {why}", path.display()))?;
    Ok(settings)
}

/// Saves the settings in the config file at `path`, leaving the rest of the file as it is.
pub fn write(path: &Path, settings: &ServeSettings) -> Result<(), String> {
    let name = path.display();
    let mut doc = read_document(path)?.unwrap_or_default();
    let table = doc
        .entry(TABLE)
        .or_insert(toml_edit::table())
        .as_table_mut()
        .ok_or_else(|| format!("{name}: {TABLE} must be a table"))?;
    table["start"] = value(settings.start);
    let mut set = |key: &str, item: Option<Item>| match item {
        Some(item) => table[key] = item,
        None => drop(table.remove(key)),
    };
    set("model", settings.model.as_deref().map(value));
    set("ctx_len", settings.ctx_len.map(|n| value(i64::from(n))));
    set("power_mode", settings.power_mode.as_deref().map(value));
    let extra = Some(settings.extra_args.as_str()).filter(|s| !s.is_empty());
    set("extra_args", extra.map(value));
    // in the settings' order, whichever was set first (keys nektar doesn't know go last)
    let rank = |key: &toml_edit::Key| KEYS.iter().position(|k| *k == key.get());
    table.sort_values_by(|a, _, b, _| {
        rank(a)
            .unwrap_or(KEYS.len())
            .cmp(&rank(b).unwrap_or(KEYS.len()))
    });

    let folder = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    // a new file in place of the old, so a crash can't leave half of one
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".new");
    fs::write(&temporary, doc.to_string()).map_err(|e| format!("{name}: {e}"))?;
    fs::rename(&temporary, path).map_err(|e| format!("{name}: {e}"))
}

fn read_document(path: &Path) -> Result<Option<DocumentMut>, String> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    text.parse()
        .map(Some)
        .map_err(|e| format!("{} is not valid TOML: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn settings() -> ServeSettings {
        ServeSettings {
            start: false,
            model: Some("qwen3:0.6b".into()),
            ctx_len: Some(32768),
            power_mode: Some("balanced".into()),
            extra_args: "--prefix-slots 16 --model-extension 'my ext.json'".into(),
        }
    }

    #[test]
    fn the_defaults_while_there_is_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nektar/config.toml");
        assert_eq!(read(&path).unwrap(), ServeSettings::default());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "[other]\nx = 1\n").unwrap();
        assert_eq!(read(&path).unwrap(), ServeSettings::default());
    }

    #[test]
    fn saved_settings_read_back_and_the_rest_of_the_file_stays() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nektar/config.toml");
        write(&path, &settings()).unwrap();
        assert_eq!(read(&path).unwrap(), settings());
        // written in the settings' order, whatever order they were set in
        let mode_only = ServeSettings {
            power_mode: Some("turbo".into()),
            ..ServeSettings::default()
        };
        let other = dir.path().join("other.toml");
        write(&other, &mode_only).unwrap();
        write(
            &other,
            &ServeSettings {
                ctx_len: Some(8),
                ..mode_only
            },
        )
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(&other).unwrap(),
            "[flm_serve]\nstart = true\nctx_len = 8\npower_mode = \"turbo\"\n"
        );

        let mine = "# my notes\n[searx]\nurl = \"http://localhost:8888\" # local\n\n";
        let saved = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, format!("{mine}{saved}")).unwrap();
        write(&path, &ServeSettings::default()).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text, format!("{mine}[flm_serve]\nstart = true\n"));
        assert_eq!(read(&path).unwrap(), ServeSettings::default());
    }

    #[test]
    fn a_broken_file_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[flm_serve\n").unwrap();
        assert!(read(&path).unwrap_err().contains("is not valid TOML"));
        assert!(write(&path, &settings()).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[flm_serve\n");

        std::fs::write(&path, "[flm_serve]\nctx_len = \"big\"\n").unwrap();
        assert!(
            read(&path)
                .unwrap_err()
                .ends_with("flm_serve.ctx_len must be a whole number")
        );
    }

    #[test]
    fn the_page_s_settings_are_checked() {
        let from = |v: Value| ServeSettings::from_json(&v);
        assert_eq!(
            from(
                json!({"start": false, "model": "qwen3:0.6b", "ctx_len": 32768,
                        "power_mode": "balanced",
                        "extra_args": "--prefix-slots 16 --model-extension 'my ext.json'"})
            ),
            Ok(settings())
        );
        assert_eq!(
            from(json!({"model": " ", "power_mode": null})),
            Ok(ServeSettings::default())
        );
        assert!(
            from(json!({"power_mode": "fast"}))
                .unwrap_err()
                .contains("not a power mode")
        );
        assert!(from(json!({"ctx_len": -1})).is_err());
        assert!(from(json!({"ctx_len": 0})).is_err());
        assert!(from(json!({"model": "--port"})).is_err());
        assert!(
            from(json!({"extra_args": "--port=1"}))
                .unwrap_err()
                .contains("sets the port")
        );
        assert!(from(json!({"extra_args": "-c 4096"})).is_err());
        assert!(
            from(json!({"extra_args": "'open"}))
                .unwrap_err()
                .contains("unclosed quote")
        );
    }

    #[test]
    fn flm_serve_s_arguments() {
        assert_eq!(
            settings().args(52625),
            [
                "serve",
                "qwen3:0.6b",
                "--port",
                "52625",
                "--ctx-len",
                "32768",
                "--pmode",
                "balanced",
                "--prefix-slots",
                "16",
                "--model-extension",
                "my ext.json"
            ]
        );
        assert_eq!(
            ServeSettings::default().args(1234),
            ["serve", "--port", "1234"]
        );
    }
}
