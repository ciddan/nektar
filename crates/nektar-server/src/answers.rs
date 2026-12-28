//! Reading what outside programs answer. Each has types of its own beside the code that asks it
//! (runner/router.rs, comfy/answers.rs); here is what they share: a part in a shape Nektar
//! doesn't know is left out rather than failing the rest, and is said in the log, once.

use std::collections::HashSet;
use std::sync::LazyLock;

use parking_lot::Mutex;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// The most notes remembered, so that a program answering something new each time doesn't fill
/// the memory; past it nothing new is said.
const MOST_NOTES: usize = 500;
/// The most characters shown of a word Nektar doesn't know.
const SHOWN: usize = 60;

static NOTED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);

/// Says in the log that `program` answered something Nektar doesn't know, the first time it does:
/// most of these questions are asked again and again.
pub fn note(program: &str, what: &str) {
    let line = format!("{program}'s answer isn't as Nektar knows it: {what}");
    let mut noted = NOTED.lock();
    if noted.len() < MOST_NOTES && !noted.contains(&line) {
        tracing::warn!("{line}");
        noted.insert(line);
    }
}

/// `value`, `what` of `program`'s answer, if it has the shape `T` knows. None for one left out or
/// null, and for one in another shape, which is noted: by its kind, as what it holds may be the
/// user's.
pub fn known<T: DeserializeOwned>(program: &str, what: &str, value: Option<&Value>) -> Option<T> {
    let value = value.filter(|value| !value.is_null())?;
    let read = serde_json::from_value(value.clone()).ok();
    if read.is_none() {
        note(program, &format!("{what} is {}", kind(value)));
    }
    read
}

/// A word Nektar doesn't know, quoted, and cut when it's long.
pub fn quoted(word: &str) -> String {
    let mut shown: String = word.chars().take(SHOWN).collect();
    if shown.len() < word.len() {
        shown.push('…');
    }
    format!("\"{shown}\"")
}

fn kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "empty",
        Value::Bool(_) => "true or false",
        Value::Number(_) => "a number Nektar can't use",
        Value::String(_) => "a text Nektar can't use",
        Value::Array(_) => "a list Nektar can't read",
        Value::Object(_) => "an object Nektar can't read",
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_part_in_another_shape_is_left_out() {
        let answer = json!({"n": 3, "none": null, "odd": "three"});
        let read = |key: &str| known::<u64>("A test", key, answer.get(key));
        assert_eq!(read("n"), Some(3));
        assert_eq!(read("none"), None);
        assert_eq!(read("gone"), None);
        let noted = |what: &str| NOTED.lock().iter().any(|line| line.contains(what));
        assert!(!noted("A test"), "nothing odd yet");
        assert_eq!(read("odd"), None);
        assert!(noted(
            "A test's answer isn't as Nektar knows it: odd is a text"
        ));
        assert!(!noted("three"), "what it held stays out of the log");
    }

    #[test]
    fn a_long_word_is_cut() {
        assert_eq!(quoted("warming"), "\"warming\"");
        assert_eq!(quoted(&"é".repeat(61)), format!("\"{}…\"", "é".repeat(60)));
    }
}
