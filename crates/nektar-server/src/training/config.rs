//! A training's config: the `ostris_config.yml` of its zip, with the settings asked for put over
//! it, checked before a GPU is rented for it.
//!
//! AI Toolkit reads each setting with a default, so one that is misspelt is ignored without a
//! word, and costs a whole run. A setting is therefore only changed where the config has it, or
//! where it is one of the few known to be left out ([`LEFT_OUT`]), and only to a value of the
//! same kind. What depends on the pod is Nektar's to say ([`for_pod`]).

use serde_json::{Map, Value, json};

use crate::comfy::alike;

/// Where trainings go on a pod: its volume disk, which is still there when it is stopped.
pub const TRAINING_FOLDER: &str = "/workspace/output";
/// The one kind of training Nektar can follow.
const KIND: &str = "diffusion_trainer";
const MAX_STEPS: u64 = 100_000;
const MAX_NAME: usize = 64;

/// Settings a config may leave out, each with a value of its kind.
const LEFT_OUT: [(&str, Kind); 7] = [
    ("train.steps", Kind::Whole),
    ("train.skip_first_sample", Kind::Bool),
    ("train.disable_sampling", Kind::Bool),
    ("save.save_every", Kind::Whole),
    ("save.max_step_saves_to_keep", Kind::Whole),
    ("sample.sample_every", Kind::Whole),
    ("sample.samples", Kind::List),
];

/// Settings that count something, by their last part: a whole number, one at least. Another
/// number may become a fraction, as `guidance_scale: 4` may be 3.5.
const COUNTS: [&str; 15] = [
    "steps",
    "save_every",
    "max_step_saves_to_keep",
    "sample_every",
    "batch_size",
    "gradient_accumulation",
    "linear",
    "num_repeats",
    "num_frames",
    "sample_steps",
    "width",
    "height",
    "resolution",
    "log_every",
    "switch_boundary_every",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Bool,
    Whole,
    Number,
    Text,
    List,
    Settings,
    Nothing,
}

impl Kind {
    fn of(path: &str, value: &Value) -> Self {
        match value {
            Value::Null => Self::Nothing,
            Value::Bool(_) => Self::Bool,
            Value::Number(_) if COUNTS.contains(&last(path)) => Self::Whole,
            Value::Number(_) => Self::Number,
            Value::String(_) => Self::Text,
            Value::Array(_) => Self::List,
            Value::Object(_) => Self::Settings,
        }
    }

    fn words(self) -> &'static str {
        match self {
            Self::Bool => "true or false",
            Self::Whole => "a whole number, 1 or more",
            Self::Number => "a number",
            Self::Text => "text",
            Self::List => "a list",
            Self::Settings => "settings, each changed by its own path",
            Self::Nothing => "a single value",
        }
    }

    fn takes(self, value: &Value) -> bool {
        match self {
            Self::Bool => value.is_boolean(),
            Self::Whole => value.as_u64().is_some_and(|n| n >= 1),
            Self::Number => value.is_number(),
            Self::Text => value.is_string(),
            Self::List => value.is_array(),
            Self::Settings => false,
            Self::Nothing => !value.is_array() && !value.is_object(),
        }
    }
}

/// The last part of a setting's path that names it: `resolution` of `datasets.0.resolution.1`.
fn last(path: &str) -> &str {
    path.rsplit('.')
        .find(|part| part.parse::<usize>().is_err())
        .unwrap_or(path)
}

/// A config ready to train by, but for what depends on the pod.
#[derive(Debug)]
pub struct Prepared {
    /// as asked for or as the config has it, in the characters AI Toolkit's folders take
    pub name: String,
    pub config: Value,
    pub steps: u32,
    /// its base model's Hugging Face repository
    pub model: Option<String>,
    /// what a caption's file name ends in
    pub caption_ext: String,
    /// a caption for the pictures without one
    pub has_default_caption: bool,
}

/// Reads a config and puts `overrides` over it, the later ones over the earlier. Answers all
/// that is wrong with it, each in a sentence.
pub fn prepare(
    text: &str,
    name: Option<&str>,
    overrides: &[&Map<String, Value>],
) -> Result<Prepared, Vec<String>> {
    let mut config: Value = crate::manifests::read_yaml(text)
        .map_err(|why| vec![format!("ostris_config.yml can't be read: {why}")])?;
    let process = the_process(&mut config).map_err(|why| vec![why.to_owned()])?;
    let mut problems = Vec::new();
    for (path, value) in overrides.iter().flat_map(|set| set.iter()) {
        if let Err(why) = put(process, path, value) {
            problems.push(why);
        }
    }
    // what a config says nothing of
    for (section, setting, value) in [
        ("train", "steps", 1000),
        ("save", "save_every", 250),
        ("sample", "sample_every", 250),
    ] {
        if let Some(section) = process.get_mut(section).and_then(Value::as_object_mut) {
            section.entry(setting).or_insert_with(|| json!(value));
        }
    }
    // Nektar's own, as is what `for_pod` sets
    process["training_folder"] = json!(TRAINING_FOLDER);
    process["sqlite_db_path"] = json!("./aitk_db.db");
    process["device"] = json!("cuda");
    process["datasets"][0]["folder_path"] = json!("");
    if !process["logging"].is_object() {
        process["logging"] = json!({});
    }
    process["logging"]["use_ui_logger"] = json!(true);
    if process["save"].is_object() {
        process["save"]["push_to_hub"] = json!(false);
    }

    let steps = process["train"]["steps"].as_u64();
    let steps = steps.filter(|n| (1..=MAX_STEPS).contains(n));
    let steps = steps.and_then(|n| u32::try_from(n).ok());
    if steps.is_none() {
        problems.push(format!("train.steps must be from 1 to {MAX_STEPS}."));
    }
    let mut left = Vec::new();
    placeholders(process, "", &mut left);
    problems.extend(left);
    let model = process["model"]["name_or_path"].as_str().map(str::to_owned);

    let (caption_ext, has_default_caption) = captions(&config);
    let given = name.or_else(|| config["config"]["name"].as_str());
    let name = given.and_then(folder_name);
    if name.is_none() {
        problems.push(
            "The training has no name: give one, or fill in config.name in ostris_config.yml."
                .to_owned(),
        );
    }
    match (name, steps) {
        (Some(name), Some(steps)) if problems.is_empty() => Ok(Prepared {
            name,
            config,
            steps,
            model,
            caption_ext,
            has_default_caption,
        }),
        _ => Err(problems),
    }
}

/// What a config's captions end in, and whether it has one for the pictures without.
pub fn captions(config: &Value) -> (String, bool) {
    let dataset = &config["config"]["process"][0]["datasets"][0];
    let ext = dataset["caption_ext"].as_str().unwrap_or("txt");
    let default = dataset["default_caption"].as_str().unwrap_or_default();
    let ext = ext.trim_start_matches('.').to_owned();
    (ext, !default.trim().is_empty())
}

/// The config for a pod that keeps its datasets in `datasets`, of the training named `name`.
pub fn for_pod(mut config: Value, name: &str, datasets: &str) -> Value {
    config["config"]["name"] = json!(name);
    let folder = format!("{}/{name}", datasets.trim_end_matches('/'));
    config["config"]["process"][0]["datasets"][0]["folder_path"] = json!(folder);
    config
}

/// The one process a config has, which its settings are in.
fn the_process(config: &mut Value) -> Result<&mut Value, &'static str> {
    if config["job"] != "extension" {
        return Err("ostris_config.yml isn't a training: its `job` must be \"extension\".");
    }
    let processes = config
        .get_mut("config")
        .and_then(|c| c.get_mut("process"))
        .and_then(Value::as_array_mut);
    let Some([process]) = processes.map(Vec::as_mut_slice) else {
        return Err("ostris_config.yml must have one entry in config.process.");
    };
    if process["type"] != KIND {
        return Err("ostris_config.yml's process must be of the type \"diffusion_trainer\".");
    }
    let one_dataset = process["datasets"]
        .as_array()
        .is_some_and(|sets| matches!(sets.as_slice(), [Value::Object(_)]));
    if !one_dataset {
        return Err("ostris_config.yml must have one entry in datasets, for the zip's images.");
    }
    if !process["train"].is_object() || !process["model"].is_object() {
        return Err("ostris_config.yml has no `train` or no `model` section.");
    }
    Ok(process)
}

/// Puts `value` in the setting at `path`.
fn put(process: &mut Value, path: &str, value: &Value) -> Result<(), String> {
    let path = path.strip_prefix("config.process[0].").unwrap_or(path);
    if matches!(path, "name" | "config.name") {
        return Err("The training's name isn't a setting: give it as its name.".to_owned());
    }
    if is_nektars(path) {
        return Err(format!("{path} is Nektar's to set."));
    }
    let kind = match find(process, path) {
        Some(old) => Kind::of(path, old),
        None => match LEFT_OUT.iter().find(|(known, _)| *known == path) {
            Some((_, kind)) => *kind,
            None => return Err(unknown(process, path)),
        },
    };
    if !kind.takes(value) {
        return Err(format!("{path} must be {}.", kind.words()));
    }
    if let Value::Array(items) = value {
        check_items(path, find(process, path), items)?;
    }
    if let Some(place) = find_mut(process, path) {
        *place = value.clone();
    } else if let Some((section, setting)) = path.split_once('.') {
        if !process[section].is_object() {
            process[section] = json!({});
        }
        process[section][setting] = value.clone();
    }
    Ok(())
}

fn is_nektars(path: &str) -> bool {
    let first = |n| path.split('.').take(n).collect::<Vec<_>>().join(".");
    matches!(
        path,
        "type" | "training_folder" | "sqlite_db_path" | "device" | "datasets" | "datasets.0"
    ) || matches!(
        first(2).as_str(),
        "save.push_to_hub" | "logging.use_ui_logger"
    ) || path == "datasets.0.folder_path"
}

/// The items of a list: prompts for `sample.samples`, else of the kind the list has.
fn check_items(path: &str, old: Option<&Value>, items: &[Value]) -> Result<(), String> {
    if path == "sample.samples" {
        let has_prompt = |item: &Value| {
            item["prompt"]
                .as_str()
                .is_some_and(|prompt| !prompt.trim().is_empty())
        };
        return if items.iter().all(has_prompt) {
            Ok(())
        } else {
            Err(format!("{path} must be a list of {{\"prompt\": text}}."))
        };
    }
    let Some(kind) = old
        .and_then(|old| old.get(0))
        .map(|item| Kind::of(path, item))
    else {
        return Ok(());
    };
    if items.iter().all(|item| kind.takes(item)) {
        Ok(())
    } else {
        Err(format!("Each item of {path} must be {}.", kind.words()))
    }
}

/// Where a path leads, as JSON Pointer has it.
fn pointer(path: &str) -> String {
    format!("/{}", path.replace('.', "/"))
}

fn find<'a>(process: &'a Value, path: &str) -> Option<&'a Value> {
    process.pointer(&pointer(path))
}

fn find_mut<'a>(process: &'a mut Value, path: &str) -> Option<&'a mut Value> {
    process.pointer_mut(&pointer(path))
}

/// That there is no such setting, with those most like it.
fn unknown(process: &Value, path: &str) -> String {
    let mut known = Vec::new();
    paths(process, "", &mut known);
    known.extend(LEFT_OUT.iter().map(|(path, _)| (*path).to_owned()));
    known.retain(|known| !is_nektars(known));
    known.sort();
    known.dedup();
    // by its own name first, as the section is what is most often wrong or left out
    let like = |known: &str| alike(last(path), last(known)) + alike(path, known) / 2.0;
    let mut known: Vec<(f64, String)> = known.into_iter().map(|k| (like(&k), k)).collect();
    known.retain(|(like, _)| *like >= 0.7);
    known.sort_by(|a, b| b.0.total_cmp(&a.0));
    let closest: Vec<String> = known.into_iter().take(3).map(|(_, path)| path).collect();
    let hint = if closest.is_empty() {
        String::new()
    } else {
        format!(" Did you mean {}?", closest.join(" or "))
    };
    format!("The config has no setting {path}, and AI Toolkit would ignore it.{hint}")
}

/// The path of every setting that isn't a section.
fn paths(value: &Value, at: &str, found: &mut Vec<String>) {
    let below = |key: &str| {
        if at.is_empty() {
            key.to_owned()
        } else {
            format!("{at}.{key}")
        }
    };
    match value {
        Value::Object(settings) => {
            for (key, value) in settings {
                paths(value, &below(key), found);
            }
        }
        Value::Array(items) if items.first().is_some_and(Value::is_object) => {
            if at != "datasets" {
                found.push(at.to_owned());
                return;
            }
            for (i, value) in items.iter().enumerate() {
                paths(value, &below(&i.to_string()), found);
            }
        }
        _ => found.push(at.to_owned()),
    }
}

/// Every `<placeholder>` of the skill's template that is still there.
fn placeholders(value: &Value, at: &str, found: &mut Vec<String>) {
    let below = |key: &str| {
        if at.is_empty() {
            key.to_owned()
        } else {
            format!("{at}.{key}")
        }
    };
    match value {
        Value::String(text) => {
            if let Some(name) = placeholder(text) {
                found.push(format!("{at} still has the placeholder <{name}>."));
            }
        }
        Value::Object(settings) => {
            for (key, value) in settings {
                placeholders(value, &below(key), found);
            }
        }
        Value::Array(items) => {
            for (i, value) in items.iter().enumerate() {
                placeholders(value, &below(&i.to_string()), found);
            }
        }
        _ => {}
    }
}

/// The first `<word>` in a text, as the template writes what is to be filled in.
fn placeholder(text: &str) -> Option<&str> {
    text.split('<').skip(1).find_map(|rest| {
        let name = &rest[..rest.find('>')?];
        let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
        (!name.is_empty() && name.chars().all(word)).then_some(name)
    })
}

/// A name as AI Toolkit's folders and files take it; none when nothing of it is left.
fn folder_name(given: &str) -> Option<String> {
    if placeholder(given).is_some() {
        return None;
    }
    let kept: String = given
        .trim()
        .chars()
        .map(|c| match c {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '.' => c,
            _ => '_',
        })
        .take(MAX_NAME)
        .collect();
    let name = kept.trim_matches(|c| matches!(c, '.' | '_' | '-'));
    (!name.is_empty()).then(|| name.to_owned())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// The user's own template, filled in.
    pub fn filled() -> String {
        let mut text = include_str!("../../tests/ostris_config.yml")
            .replace("\r\n", "\n")
            .replace("<run_name>", "mira_v1")
            .replace("<trigger>", "mira");
        for n in 1..=4 {
            text = text.replace(&format!("<prompt_{n}>"), "a portrait of mira");
        }
        text
    }

    fn with(overrides: Value) -> Result<Prepared, Vec<String>> {
        let Value::Object(overrides) = overrides else {
            panic!("settings")
        };
        prepare(&filled(), None, &[&overrides])
    }

    fn process(prepared: &Prepared) -> &Value {
        &prepared.config["config"]["process"][0]
    }

    #[test]
    fn the_config_is_kept_but_for_what_is_nektars() {
        let prepared = with(json!({})).unwrap();
        assert_eq!(prepared.name, "mira_v1");
        assert_eq!(prepared.steps, 2000);
        assert_eq!(prepared.model.as_deref(), Some("krea/Krea-2-Raw"));
        assert_eq!(process(&prepared)["training_folder"], TRAINING_FOLDER);
        assert_eq!(process(&prepared)["train"]["lr"], json!(0.000_001));
        let config = for_pod(prepared.config, "mira_v1_2", "/app/datasets/");
        assert_eq!(config["config"]["name"], "mira_v1_2");
        let dataset = &config["config"]["process"][0]["datasets"][0];
        assert_eq!(dataset["folder_path"], "/app/datasets/mira_v1_2");
        assert_eq!(config["meta"]["name"], "[name]", "AI Toolkit fills that in");
    }

    #[test]
    fn settings_are_put_over_it_the_later_ones_last() {
        let all = json!({"train.steps": 1000, "train.skip_first_sample": true});
        let own = json!({"train.steps": 1500, "sample.guidance_scale": 3.5,
                         "config.process[0].datasets.0.resolution": [1024],
                         "sample.samples": [{"prompt": "mira at sea"}]});
        let (Value::Object(all), Value::Object(own)) = (all, own) else {
            unreachable!()
        };
        let prepared = prepare(&filled(), Some("Mira: v2 "), &[&all, &own]).unwrap();
        assert_eq!(prepared.name, "Mira__v2");
        assert_eq!(prepared.steps, 1500);
        let process = process(&prepared);
        assert_eq!(process["train"]["skip_first_sample"], true);
        assert_eq!(process["sample"]["guidance_scale"], 3.5);
        assert_eq!(process["datasets"][0]["resolution"], json!([1024]));
        assert_eq!(process["sample"]["samples"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_setting_a_config_leaves_out_may_be_given_when_it_is_known() {
        let text = filled().replace("        disable_sampling: false\n", "");
        let text = text.replace("        steps: 2000\n", "");
        assert_eq!(prepare(&text, None, &[]).unwrap().steps, 1000);
        let Value::Object(off) = json!({"train.disable_sampling": true}) else {
            unreachable!()
        };
        let prepared = prepare(&text, None, &[&off]).unwrap();
        assert_eq!(process(&prepared)["train"]["disable_sampling"], true);
    }

    #[test]
    fn a_misspelt_setting_or_one_of_another_kind_is_refused() {
        for (overrides, why) in [
            (json!({"train.stesp": 1000}), "Did you mean train.steps"),
            (json!({"steps": 1000}), "Did you mean train.steps"),
            (
                json!({"train.skip_first_samples": true}),
                "train.skip_first_sample",
            ),
            (
                json!({"zebra": 1}),
                "no setting zebra, and AI Toolkit would ignore it.",
            ),
            (json!({"train.steps": "1000"}), "a whole number"),
            (json!({"train.steps": 10.5}), "a whole number"),
            (json!({"train.steps": 0}), "a whole number"),
            (json!({"train.skip_first_sample": 1}), "true or false"),
            (json!({"train.optimizer": 3}), "must be text"),
            (
                json!({"train": {"steps": 5}}),
                "each changed by its own path",
            ),
            (json!({"datasets.0.resolution": ["big"]}), "Each item"),
            (json!({"sample.samples": ["mira"]}), "\"prompt\""),
            (json!({"save.push_to_hub": true}), "Nektar's to set"),
            (json!({"training_folder": "/"}), "Nektar's to set"),
            (json!({"datasets.0.folder_path": "/"}), "Nektar's to set"),
            (json!({"config.name": "x"}), "give it as its name"),
        ] {
            let problems = with(overrides.clone()).unwrap_err();
            assert_eq!(problems.len(), 1, "{overrides}: {problems:?}");
            assert!(problems[0].contains(why), "{overrides}: {}", problems[0]);
        }
    }

    #[test]
    fn a_template_not_filled_in_is_refused_placeholder_by_placeholder() {
        let template = include_str!("../../tests/ostris_config.yml");
        let problems = prepare(template, None, &[]).unwrap_err();
        let all = problems.join("\n");
        assert!(all.contains("trigger_word still has the placeholder <trigger>."));
        assert!(all.contains("sample.samples.3.prompt still has the placeholder <prompt_4>."));
        assert!(all.contains("The training has no name"));
        assert!(!all.contains("folder_path"), "Nektar sets that: {all}");
        assert_eq!(problems.len(), 6);
    }

    #[test]
    fn what_isnt_one_diffusion_training_is_refused() {
        for (from, to, why) in [
            ("job: \"extension\"", "job: train", "`job`"),
            ("diffusion_trainer", "sd_trainer", "diffusion_trainer"),
            ("      datasets:", "      sets:", "one entry in datasets"),
            ("config:\n", "config: [\n", "can't be read"),
        ] {
            let text = filled().replacen(from, to, 1);
            let problems = prepare(&text, None, &[]).unwrap_err();
            assert!(problems[0].contains(why), "{to}: {problems:?}");
        }
    }
}
