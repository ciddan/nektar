//! A step read back from a saved reply, through the types it was written with.
//!
//! What is stored was written by every earlier Nektar, or came with an imported chat, so a step
//! is read as far as it can be: a field that is missing or can't be read is its default, and a
//! step of a kind this Nektar doesn't know is kept as it is ([`Step::Unknown`]). None of them
//! stands in the way of the rest.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value, json};

use super::{State, Step};

/// What the JSON of a message has when pictures of it were made in the background
/// ([`Step::is_background`]): the store finds those messages by it, without reading each.
pub const IN_BACKGROUND: &str = "\"background\":true";

/// The steps of a message, as its `body` keeps them.
pub fn steps_of(body: &Map<String, Value>) -> Vec<Step> {
    let kept = body.get("steps").and_then(Value::as_array);
    kept.into_iter().flatten().map(Step::read).collect()
}

/// What a step kept as JSON is, when all of it can be read.
fn whole(kept: &Value) -> Option<Step> {
    // (serde would take a number for the kind at that place)
    kept.get("kind")?.as_str()?;
    let step = Step::deserialize(kept).ok()?;
    (!matches!(step, Step::Unknown(_))).then_some(step)
}

impl Step {
    /// A step as a saved reply keeps it.
    pub fn read(kept: &Value) -> Self {
        whole(kept)
            .or_else(|| readable_part(kept))
            .unwrap_or_else(|| Step::Unknown(kept.clone()))
    }

    /// Changes a step a reply keeps as JSON: `how` changes it as read, and answers whether it did.
    /// Only the fields that differ then are written, so one this Nektar doesn't know, or can't
    /// read, stays as it is.
    pub fn change(kept: &mut Value, how: impl FnOnce(&mut Step) -> bool) -> bool {
        let mut step = Step::read(kept);
        let before = json!(step);
        if !how(&mut step) {
            return false;
        }
        let (Value::Object(before), Value::Object(after), Some(kept)) =
            (before, json!(step), kept.as_object_mut())
        else {
            return false;
        };
        for field in before.keys().filter(|field| !after.contains_key(*field)) {
            kept.remove(field);
        }
        for (field, value) in after {
            if before.get(&field) != Some(&value) {
                kept.insert(field, value);
            }
        }
        true
    }

    /// How far the step is.
    pub fn state(&self) -> State {
        match self {
            Step::Run(step) => step.state,
            Step::Clone(step) => step.state,
            Step::Install(step) => step.state,
            Step::Download(step) => step.state,
            Step::Read(step) => step.state,
            Step::Document(step) => step.state,
            Step::Proposal(step) => step.state,
            Step::Memory(step) => step.state,
            Step::Training(step) => step.state,
            Step::Image(step) => step.state,
            Step::View(step) => step.state,
            Step::Map(step) => step.state,
            Step::ImageSearch(step) => step.state,
            Step::Compact(step) => step.state,
            Step::Unread(step) => step.state,
            Step::Web(step) => step.state,
            Step::Unknown(kept) => State::deserialize(&kept["state"]).unwrap_or_default(),
        }
    }

    pub fn set_state(&mut self, state: State) {
        match self {
            Step::Run(step) => step.state = state,
            Step::Clone(step) => step.state = state,
            Step::Install(step) => step.state = state,
            Step::Download(step) => step.state = state,
            Step::Read(step) => step.state = state,
            Step::Document(step) => step.state = state,
            Step::Proposal(step) => step.state = state,
            Step::Memory(step) => step.state = state,
            Step::Training(step) => step.state = state,
            Step::Image(step) => step.state = state,
            Step::View(step) => step.state = state,
            Step::Map(step) => step.state = state,
            Step::ImageSearch(step) => step.state = state,
            Step::Compact(step) => step.state = state,
            Step::Unread(step) => step.state = state,
            Step::Web(step) => step.state = state,
            Step::Unknown(kept) => kept["state"] = json!(state),
        }
    }

    /// Whether the step is of pictures ComfyUI makes in the background, which a job follows
    /// (`turns::jobs`).
    pub fn is_background(&self) -> bool {
        match self {
            Step::Image(step) => step.background == Some(true),
            Step::Unknown(kept) => kept["background"] == true,
            _ => false,
        }
    }

    /// Whether the step is begun and not yet over.
    pub fn goes_on(&self) -> bool {
        self.state().goes_on()
    }

    /// Whether the step brings something in from outside, however it ended: what a page, a
    /// repository or a package says may be meant for the model.
    pub fn is_from_outside(&self) -> bool {
        match self {
            Step::Web(_)
            | Step::ImageSearch(_)
            | Step::Clone(_)
            | Step::Install(_)
            | Step::Download(_) => true,
            Step::Run(_)
            | Step::Read(_)
            | Step::Document(_)
            | Step::Proposal(_)
            | Step::Memory(_)
            | Step::Training(_)
            | Step::Image(_)
            | Step::View(_)
            | Step::Map(_)
            | Step::Compact(_)
            | Step::Unread(_)
            | Step::Unknown(_) => false,
        }
    }

    /// The hashes of the pictures the step keeps in the store, besides those among the reply's
    /// `files`: those a map shows on its cards, the thumbnails of those an image search found, and
    /// one the model looked at.
    pub fn pictures_kept(&self) -> Vec<&str> {
        match self {
            Step::Map(step) => {
                let places = step.places.iter();
                places
                    .filter_map(|place| place.picture.as_deref())
                    .collect()
            }
            Step::ImageSearch(step) => step.pictures.iter().map(|p| p.thumb.as_str()).collect(),
            Step::View(step) => step.hash.as_deref().into_iter().collect(),
            Step::Run(_)
            | Step::Clone(_)
            | Step::Install(_)
            | Step::Download(_)
            | Step::Read(_)
            | Step::Document(_)
            | Step::Proposal(_)
            | Step::Memory(_)
            | Step::Training(_)
            | Step::Image(_)
            | Step::Compact(_)
            | Step::Unread(_)
            | Step::Web(_)
            | Step::Unknown(_) => Vec::new(),
        }
    }
}

/// A step of a kind Nektar knows, without its fields that can't be read: each of them is its
/// default. None for one of no kind it knows.
fn readable_part(kept: &Value) -> Option<Step> {
    let fields = kept.as_object()?;
    let kind = fields.get("kind")?;
    whole(&json!({"kind": kind}))?;
    let reads = |field: &str, value: &Value| whole(&json!({"kind": kind, field: value})).is_some();
    let readable: Map<String, Value> = fields
        .iter()
        .filter(|(field, value)| *field == "kind" || reads(field, value))
        .map(|(field, value)| (field.clone(), value.clone()))
        .collect();
    whole(&Value::Object(readable))
}

/// A field that says something by being there, `null` included.
pub(super) fn present<'de, D, T>(from: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(from).map(Some)
}

/// A list without the items that can't be read.
pub(super) fn each<'de, D, T>(from: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    let items = Vec::<Value>::deserialize(from)?;
    Ok(items
        .into_iter()
        .filter_map(|item| serde_json::from_value(item).ok())
        .collect())
}
