//! The parts of AI Toolkit's config that Nektar reads and sets, each reached in one place. What
//! isn't there reads as left out: the config was checked when the training was asked for
//! (`prepare`, in config.rs), and AI Toolkit has a default for the rest.

use serde_json::{Value, json};

/// Where the one process of a training is, which its settings are in.
const PROCESS: &str = "/config/process/0";

/// A config, read.
#[derive(Clone, Copy)]
pub struct Parts<'a>(&'a Value);

impl<'a> Parts<'a> {
    pub fn of(config: &'a Value) -> Self {
        Self(config)
    }

    fn text(self, path: &str) -> Option<&'a str> {
        self.0.pointer(path)?.as_str()
    }

    fn setting(self, path: &str) -> Option<&'a Value> {
        self.0.pointer(PROCESS)?.pointer(path)
    }

    /// The training's name.
    pub fn name(self) -> Option<&'a str> {
        self.text("/config/name")
    }

    /// Its base model's Hugging Face repository.
    pub fn model(self) -> Option<&'a str> {
        self.setting("/model/name_or_path")?.as_str()
    }

    /// The word its captions teach, if any.
    pub fn trigger_word(self) -> Option<&'a str> {
        let word = self.setting("/trigger_word")?.as_str()?.trim();
        (!word.is_empty()).then_some(word)
    }

    /// What its captions' file names end in, without the dot.
    pub fn caption_ext(self) -> &'a str {
        let ext = self.setting("/datasets/0/caption_ext");
        let ext = ext.and_then(Value::as_str).unwrap_or("txt");
        ext.trim_start_matches('.')
    }

    /// Whether it has a caption for the pictures without one.
    pub fn has_default_caption(self) -> bool {
        self.setting("/datasets/0/default_caption")
            .and_then(Value::as_str)
            .is_some_and(|caption| !caption.trim().is_empty())
    }

    /// The prompts of its samples: `samples`, each an object with its prompt, or the older
    /// `prompts`, each a text.
    pub fn prompts(self) -> Vec<String> {
        let list = |key: &str| {
            let list = self.setting(key).and_then(Value::as_array);
            list.filter(|list| !list.is_empty())
        };
        list("/sample/samples")
            .or_else(|| list("/sample/prompts"))
            .into_iter()
            .flatten()
            .map(|one| one["prompt"].as_str().or(one.as_str()))
            .map(|prompt| prompt.unwrap_or_default().to_owned())
            .collect()
    }
}

/// Names the training, and says where its pictures are.
pub fn place(config: &mut Value, name: &str, folder: &str) {
    if let Some(training) = config.get_mut("config") {
        training["name"] = json!(name);
    }
    if let Some(process) = config.pointer_mut(PROCESS)
        && let Some(dataset) = process.pointer_mut("/datasets/0")
    {
        dataset["folder_path"] = json!(folder);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_parts_nektar_reads() {
        let config = json!({"config": {"name": "mira", "process": [{
            "trigger_word": " mira ",
            "model": {"name_or_path": "krea/Krea-2-Raw"},
            "datasets": [{"caption_ext": ".caption", "default_caption": " "}],
            "sample": {"samples": [{"prompt": "a"}, {"seed": 1}], "prompts": ["old"]},
        }]}});
        let parts = Parts::of(&config);
        assert_eq!(parts.name(), Some("mira"));
        assert_eq!(parts.model(), Some("krea/Krea-2-Raw"));
        assert_eq!(parts.trigger_word(), Some("mira"));
        assert_eq!(parts.caption_ext(), "caption");
        assert!(!parts.has_default_caption());
        assert_eq!(parts.prompts(), ["a", ""]);

        let mut older = config.clone();
        older["config"]["process"][0]["sample"]["samples"] = json!([]);
        older["config"]["process"][0]["trigger_word"] = json!("  ");
        assert_eq!(Parts::of(&older).prompts(), ["old"]);
        assert_eq!(Parts::of(&older).trigger_word(), None);

        let nothing = json!({"config": {"process": []}});
        let parts = Parts::of(&nothing);
        assert_eq!((parts.name(), parts.model()), (None, None));
        assert_eq!(parts.caption_ext(), "txt");
        assert!(parts.prompts().is_empty() && !parts.has_default_caption());
    }
}
