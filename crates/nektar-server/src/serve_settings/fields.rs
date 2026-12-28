//! What a section of the settings is read from: the JSON the page sent, or a table of the config
//! file.

use serde_json::{Map, Value};
use toml_edit::TableLike;

/// A section's fields, as one of the two has them. A field that isn't there, and one with nothing
/// in it, is None; one of another kind than asked for is refused.
pub trait Fields {
    fn text(&self, key: &str) -> Result<Option<String>, String>;
    fn flag(&self, key: &str) -> Result<Option<bool>, String>;
    /// A list of texts, each trimmed and there once.
    fn list(&self, key: &str) -> Result<Option<Vec<String>>, String>;
    fn number(&self, key: &str) -> Result<Option<u32>, String>;
    /// A number, written with a decimal point or without.
    fn decimal(&self, key: &str) -> Result<Option<f64>, String>;
    /// The settings a section has in a group of their own: the page sends them as an object
    /// under `key`, and the file has them beside the others.
    fn group(&self, key: &str) -> Result<Option<Box<dyn Fields + '_>>, String>;
}

/// The settings the page sent: a field left out keeps its default; `null` or an empty string
/// means none.
pub struct JsonFields<'a>(&'a Map<String, Value>);

impl<'a> JsonFields<'a> {
    pub fn of(json: &'a Value) -> Result<Self, String> {
        json.as_object()
            .map(Self)
            .ok_or_else(|| "Expected the settings as a JSON object.".to_owned())
    }
}

impl Fields for JsonFields<'_> {
    fn text(&self, key: &str) -> Result<Option<String>, String> {
        match self.0.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => Ok(trimmed(s)),
            Some(_) => Err(format!("{key} must be text")),
        }
    }

    fn flag(&self, key: &str) -> Result<Option<bool>, String> {
        match self.0.get(key) {
            None => Ok(None),
            Some(Value::Bool(flag)) => Ok(Some(*flag)),
            Some(_) => Err(format!("{key} must be true or false")),
        }
    }

    /// (Or one text of them, separated by commas or new lines.)
    fn list(&self, key: &str) -> Result<Option<Vec<String>>, String> {
        let items: Vec<String> = match self.0.get(key) {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::String(text)) => text.split([',', '\n']).map(str::to_owned).collect(),
            Some(Value::Array(items)) => items
                .iter()
                .map(|item| item.as_str().map(str::to_owned))
                .collect::<Option<_>>()
                .ok_or_else(|| format!("{key} must be a list of texts"))?,
            Some(_) => return Err(format!("{key} must be a list of texts")),
        };
        Ok(tidy(items))
    }

    fn number(&self, key: &str) -> Result<Option<u32>, String> {
        match self.0.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(number) => number
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .map(Some)
                .ok_or_else(|| format!("{key} must be a whole number")),
        }
    }

    fn decimal(&self, key: &str) -> Result<Option<f64>, String> {
        match self.0.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(number) => number
                .as_f64()
                .map(Some)
                .ok_or_else(|| format!("{key} must be a number")),
        }
    }

    fn group(&self, key: &str) -> Result<Option<Box<dyn Fields + '_>>, String> {
        let Some(group) = self.0.get(key) else {
            return Ok(None);
        };
        Ok(Some(Box::new(JsonFields::of(group)?)))
    }
}

/// A table of the config file, as it was read.
#[derive(Clone)]
pub struct TomlFields<'a> {
    pub table: &'a dyn TableLike,
    /// `path: table`, for messages
    pub at: String,
}

impl TomlFields<'_> {
    fn wrong(&self, key: &str, kind: &str) -> String {
        format!("{}.{key} must be {kind}", self.at)
    }
}

impl Fields for TomlFields<'_> {
    fn text(&self, key: &str) -> Result<Option<String>, String> {
        match self.table.get(key) {
            None => Ok(None),
            Some(item) => item
                .as_str()
                .map(trimmed)
                .ok_or_else(|| self.wrong(key, "text")),
        }
    }

    fn flag(&self, key: &str) -> Result<Option<bool>, String> {
        match self.table.get(key) {
            None => Ok(None),
            Some(item) => item
                .as_bool()
                .map(Some)
                .ok_or_else(|| self.wrong(key, "true or false")),
        }
    }

    fn list(&self, key: &str) -> Result<Option<Vec<String>>, String> {
        let Some(item) = self.table.get(key) else {
            return Ok(None);
        };
        let items = item
            .as_array()
            .and_then(|list| list.iter().map(|v| v.as_str().map(str::to_owned)).collect())
            .ok_or_else(|| self.wrong(key, "a list of texts"))?;
        Ok(tidy(items))
    }

    fn number(&self, key: &str) -> Result<Option<u32>, String> {
        match self.table.get(key) {
            None => Ok(None),
            Some(item) => item
                .as_integer()
                .and_then(|n| u32::try_from(n).ok())
                .map(Some)
                .ok_or_else(|| self.wrong(key, "a whole number")),
        }
    }

    /// (`speed = 1` is 1.0.)
    fn decimal(&self, key: &str) -> Result<Option<f64>, String> {
        match self.table.get(key) {
            None => Ok(None),
            Some(item) => item
                .as_float()
                .or_else(|| item.as_integer().map(|n| n as f64))
                .map(Some)
                .ok_or_else(|| self.wrong(key, "a number")),
        }
    }

    fn group(&self, _: &str) -> Result<Option<Box<dyn Fields + '_>>, String> {
        Ok(Some(Box::new(self.clone())))
    }
}

/// A text without the space around it; None when nothing is left.
fn trimmed(text: &str) -> Option<String> {
    Some(text.trim().to_owned()).filter(|text| !text.is_empty())
}

/// A list's items trimmed, without empty ones or one twice; None when nothing is left.
fn tidy(items: Vec<String>) -> Option<Vec<String>> {
    let mut kept: Vec<String> = Vec::new();
    for item in items {
        let item = item.trim();
        if !item.is_empty() && !kept.iter().any(|k| k == item) {
            kept.push(item.to_owned());
        }
    }
    Some(kept).filter(|kept| !kept.is_empty())
}
