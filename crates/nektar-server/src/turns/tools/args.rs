//! A call's arguments: read once from the text the model wrote (unread.rs), then into the struct
//! of the tool that is called. A model may leave a field out, or write it as another type than the
//! tool's definition says; the call isn't refused for that. Each field has a reader that says what
//! it takes, and is what it is by default when it's given anything else.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value};

/// The arguments of a call, as the model wrote them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in crate::turns) struct Args(Map<String, Value>);

impl Args {
    /// Those that `text` has, or why it isn't a JSON object.
    pub(in crate::turns) fn parse(text: &str) -> serde_json::Result<Self> {
        serde_json::from_str(text).map(Self)
    }

    /// The text of the field `key`, when it is one.
    pub(in crate::turns) fn text(&self, key: &str) -> Option<&str> {
        self.0.get(key)?.as_str()
    }

    /// The struct a tool has them in, whose fields are read by the readers below.
    pub(super) fn read<T: DeserializeOwned + Default>(&self) -> T {
        T::deserialize(&self.0).unwrap_or_else(|error| {
            // (none of the readers fails: a field has one of another kind)
            debug_assert!(false, "a tool's arguments can't be read: {error}");
            tracing::error!("a tool's arguments can't be read: {error}");
            T::default()
        })
    }
}

/// An argument that has fields of its own: one that is no object has none of them.
impl From<&Value> for Args {
    fn from(value: &Value) -> Self {
        Args(value.as_object().cloned().unwrap_or_default())
    }
}

/// A text without the spaces around it; empty for anything else.
pub(super) fn text<'de, D: Deserializer<'de>>(from: D) -> Result<String, D::Error> {
    Ok(trimmed_text(from)?.unwrap_or_default())
}

/// A text without the spaces around it, though it be empty; none for anything else.
pub(super) fn trimmed_text<'de, D: Deserializer<'de>>(from: D) -> Result<Option<String>, D::Error> {
    Ok(text_as_written(from)?.map(|text| text.trim().to_owned()))
}

/// A text without the spaces around it; none for one that is empty, or anything else.
pub(super) fn text_if_any<'de, D: Deserializer<'de>>(from: D) -> Result<Option<String>, D::Error> {
    Ok(trimmed_text(from)?.filter(|text| !text.is_empty()))
}

/// A text with the spaces around it; none for anything else.
pub(super) fn text_as_written<'de, D: Deserializer<'de>>(
    from: D,
) -> Result<Option<String>, D::Error> {
    Ok(match Value::deserialize(from)? {
        Value::String(text) => Some(text),
        _ => None,
    })
}

/// Whether it is `true`: anything else is no.
pub(super) fn yes<'de, D: Deserializer<'de>>(from: D) -> Result<bool, D::Error> {
    Ok(Value::deserialize(from)? == true)
}

/// A whole number from 0, as [`whole`] reads it.
pub(super) fn whole_number<'de, D, T>(from: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: TryFrom<u64>,
{
    with(from, |given| T::try_from(whole(given)?).ok())
}

/// A number, as [`real`] reads it.
pub(super) fn number<'de, D: Deserializer<'de>>(from: D) -> Result<Option<f64>, D::Error> {
    with(from, real)
}

/// The whole number from 0 that `given` is, or has as text, as a model may write it.
pub(super) fn whole(given: &Value) -> Option<u64> {
    match given {
        Value::String(text) => text.trim().parse().ok(),
        given => given.as_u64(),
    }
}

/// The number that `given` is, or has as text.
pub(super) fn real(given: &Value) -> Option<f64> {
    match given {
        Value::String(text) => text.trim().parse().ok().filter(|n: &f64| n.is_finite()),
        given => given.as_f64(),
    }
}

/// An object; empty for anything else.
pub(super) fn object<'de, D: Deserializer<'de>>(from: D) -> Result<Map<String, Value>, D::Error> {
    Ok(match Value::deserialize(from)? {
        Value::Object(map) => map,
        _ => Map::new(),
    })
}

/// A list of things that have fields of their own; empty for anything else.
pub(super) fn list<'de, D, T>(from: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned + Default,
{
    Ok(match Value::deserialize(from)? {
        Value::Array(all) => all.iter().map(|one| Args::from(one).read()).collect(),
        _ => Vec::new(),
    })
}

/// As [`list`], and none when the field isn't there at all.
pub(super) fn list_if_given<'de, D, T>(from: D) -> Result<Option<Vec<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned + Default,
{
    list(from).map(Some)
}

/// Whatever is given, `null` too; none when the field isn't there at all.
pub(super) fn anything<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(from).map(Some)
}

/// What `of` makes of the field, for one with a form of its own.
pub(super) fn with<'de, D: Deserializer<'de>, T>(
    from: D,
    of: impl FnOnce(&Value) -> T,
) -> Result<T, D::Error> {
    Ok(of(&Value::deserialize(from)?))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[derive(Debug, Default, PartialEq, Deserialize)]
    #[serde(default)]
    struct Every {
        #[serde(deserialize_with = "text")]
        text: String,
        #[serde(deserialize_with = "trimmed_text")]
        trimmed_text: Option<String>,
        #[serde(deserialize_with = "text_if_any")]
        text_if_any: Option<String>,
        #[serde(deserialize_with = "text_as_written")]
        text_as_written: Option<String>,
        #[serde(deserialize_with = "yes")]
        yes: bool,
        #[serde(deserialize_with = "whole_number")]
        whole_number: Option<u64>,
        #[serde(deserialize_with = "number")]
        number: Option<f64>,
        #[serde(deserialize_with = "object")]
        object: Map<String, Value>,
        #[serde(deserialize_with = "list")]
        list: Vec<Every>,
        #[serde(deserialize_with = "list_if_given")]
        list_if_given: Option<Vec<Every>>,
        #[serde(deserialize_with = "anything")]
        anything: Option<Value>,
    }

    /// What the fields are when each is given `value`.
    fn every(value: &Value) -> Every {
        let fields = [
            "text",
            "trimmed_text",
            "text_if_any",
            "text_as_written",
            "yes",
            "whole_number",
            "number",
            "object",
            "list",
            "list_if_given",
            "anything",
        ];
        let fields = fields.into_iter();
        Args(fields.map(|f| (f.to_owned(), value.clone())).collect()).read()
    }

    #[test]
    fn what_a_field_can_t_take_is_as_if_it_were_left_out() {
        assert_eq!(Args::default().read::<Every>(), Every::default());
        let none = |value: &Value| Every {
            list_if_given: Some(Vec::new()),
            anything: Some(value.clone()),
            ..Every::default()
        };
        assert_eq!(every(&Value::Null), none(&Value::Null));
        let text = json!(" 7 ");
        let read = Every {
            text: "7".into(),
            trimmed_text: Some("7".into()),
            text_if_any: Some("7".into()),
            text_as_written: Some(" 7 ".into()),
            whole_number: Some(7),
            number: Some(7.0),
            ..none(&text)
        };
        assert_eq!(every(&text), read);
        let blank = json!(" ");
        let read = Every {
            trimmed_text: Some(String::new()),
            text_as_written: Some(" ".into()),
            ..none(&blank)
        };
        assert_eq!(every(&blank), read);
        let number = json!(7);
        let read = Every {
            whole_number: Some(7),
            number: Some(7.0),
            ..none(&number)
        };
        assert_eq!(every(&number), read);
        let below = json!(-1.5);
        let read = Every {
            number: Some(-1.5),
            ..none(&below)
        };
        assert_eq!(every(&below), read);
        for (text, whole, real) in [
            ("-1.5", None, Some(-1.5)),
            ("2.0", None, Some(2.0)),
            ("two", None, None),
            ("inf", None, None),
        ] {
            let read = every(&json!(text));
            assert_eq!((read.whole_number, read.number), (whole, real), "{text}");
        }
        let yes = json!(true);
        assert_eq!(
            every(&yes),
            Every {
                yes: true,
                ..none(&yes)
            }
        );
    }

    #[test]
    fn a_list_keeps_a_place_for_each_thing_in_it() {
        let read = every(&json!([{"text": "a", "unknown": 1}, 7]));
        assert_eq!(read.list.len(), 2);
        assert_eq!(read.list[0].text, "a");
        assert_eq!(read.list[1], Every::default());
        assert_eq!(read.list_if_given, Some(read.list));
    }

    #[test]
    fn a_field_written_twice_is_as_it_was_written_last() {
        let args = Args::parse(r#"{"text": "a", "text": "b"}"#).unwrap();
        assert_eq!(args.read::<Every>().text, "b");
        assert_eq!(args.text("text"), Some("b"));
    }
}
