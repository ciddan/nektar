//! What a turn needs to know of the model it is written with.

use serde_json::Value;

use crate::App;
use crate::routes::{health_now, listed_models};

/// What is known of a model.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ModelFacts {
    /// it reads pictures
    pub sees: bool,
    /// its context, in tokens
    pub context: Option<u64>,
}

impl ModelFacts {
    /// As `/v1/models` lists it; its context as `/health` has it, for the model loaded, when the
    /// list doesn't say. A model no runner lists has none.
    pub async fn of(app: &App, model: &str) -> Self {
        let listed = listed_models(app).await;
        let entry = listed.iter().find(|m| m["id"] == model);
        let mut facts = entry.map(Self::listed).unwrap_or_default();
        if facts.context.is_none() {
            facts.context = health_now(app)
                .await
                .filter(|health| health.model.as_deref() == Some(model))
                .map(|health| health.context_tokens)
                .filter(|&size| size > 0);
        }
        facts
    }

    /// What a model's entry in the list says: the runners' own fields, which `/v1/models` passes
    /// on.
    fn listed(entry: &Value) -> Self {
        ModelFacts {
            sees: entry["input_modalities"]
                .as_array()
                .is_some_and(|kinds| kinds.iter().any(|kind| kind == "image")),
            context: entry["context_length"].as_u64().filter(|&size| size > 0),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_model_s_facts_are_read_from_its_entry_as_far_as_that_says() {
        let facts = |sees, context| ModelFacts { sees, context };
        for (entry, read) in [
            (
                json!({"input_modalities": ["text", "image"], "context_length": 4096}),
                facts(true, Some(4096)),
            ),
            (
                json!({"input_modalities": ["text"], "context_length": 0}),
                facts(false, None),
            ),
            (json!({"context_length": "large"}), facts(false, None)),
            (json!({}), ModelFacts::default()),
        ] {
            assert_eq!(ModelFacts::listed(&entry), read, "{entry}");
        }
    }
}
