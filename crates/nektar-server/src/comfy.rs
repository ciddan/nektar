//! ComfyUI workflows that a skill carries, and running them. The model never writes or edits a
//! workflow: it names a skill's workflow file and gives values for its slots, and Nektar sets
//! those values in a copy of the graph.
//!
//! A workflow is ComfyUI's API export (Workflow → Export (API)): an object of nodes, each with
//! its `class_type`, its `inputs` and `_meta.title`. A slot is marked in a node's title:
//!
//! - `@prompt` on a node with one input that takes a value (CLIPTextEncode's `text`) makes that
//!   input the slot `prompt`; on a node with an input of that name, it is that input;
//! - `@negative=text` makes the input `text` the slot `negative`;
//! - other words in the title stay as they are: "Positive @prompt" is fine;
//! - one name on two nodes is one slot that sets both, when the two take the same type.
//!
//! An input linked to another node's output (`["4", 0]`) can't be a slot. What a slot takes
//! comes from ComfyUI (`GET /object_info`): a whole number or a number with its limits, text,
//! yes or no, or one of a list of names. Nektar's own caps go on top (see [`Caps`]).

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

/// Most pictures one run may make, in a slot named `batch_size`.
const MAX_BATCH: u64 = 4;
/// Most pixels a picture may have, width × height, on a node that has both.
const MAX_PIXELS: u64 = 4 << 20;
/// Longest text a slot takes, in characters.
const MAX_TEXT: usize = 4000;
/// The strongest a LoRA may be set, either way.
const MAX_LORA_STRENGTH: f64 = 5.0;
/// The value that asks for a random seed, in a slot named `seed` or `noise_seed`.
const RANDOM_SEED: i64 = -1;

/// A workflow as its file has it, with the slots its titles name.
#[derive(Debug, Clone)]
pub struct Workflow {
    graph: Map<String, Value>,
    pub slots: Vec<Slot>,
}

/// A workflow filled in: the graph to run, and the values set in its slots, with the seeds Nektar
/// picked.
#[derive(Debug, Clone)]
pub struct Filled {
    pub graph: Map<String, Value>,
    pub set: Map<String, Value>,
}

/// One slot: its name, the inputs it sets, and the value the file has for them.
#[derive(Debug, Clone, PartialEq)]
pub struct Slot {
    pub name: String,
    pub targets: Vec<Target>,
    pub default: Value,
}

/// An input a slot sets: its node's id and class, and its name.
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub node: String,
    pub class: String,
    pub input: String,
}

/// What a slot takes, as ComfyUI says.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Whole {
        min: Option<i64>,
        max: Option<i64>,
    },
    Number {
        min: Option<f64>,
        max: Option<f64>,
    },
    Text,
    YesNo,
    Choice(Vec<String>),
    /// LoraManager's list of LoRAs, as the file has it: the model switches on those it names, at
    /// the strength it gives, and no others
    Loras(Value),
    /// a picture ComfyUI loads from its input folder (Load Image's `image`): one from the chat,
    /// which Nektar uploads there first ([`Comfy::upload`])
    Picture,
}

/// The folder in ComfyUI's input folder the chat's pictures go to.
pub const UPLOAD_FOLDER: &str = "nektar";

impl Workflow {
    /// Reads a workflow file, or says why it can't be run.
    pub fn read(bytes: &[u8]) -> Result<Workflow, String> {
        let value: Value =
            serde_json::from_slice(bytes).map_err(|_| "This isn't a JSON file.".to_owned())?;
        let Value::Object(graph) = value else {
            return Err("This isn't a ComfyUI workflow.".to_owned());
        };
        if graph.contains_key("nodes") && graph.contains_key("links") {
            return Err(
                "This is the editor's workflow. Export it with Workflow → Export (API), \
                        which is the form ComfyUI runs."
                    .to_owned(),
            );
        }
        if graph.is_empty() {
            return Err("This workflow has no nodes.".to_owned());
        }
        for (id, node) in &graph {
            let is_node = node["class_type"].is_string() && node["inputs"].is_object();
            if !is_node {
                return Err(format!(
                    "Node {id} has no class_type and inputs: this isn't a ComfyUI workflow in \
                     API form."
                ));
            }
        }
        let mut slots: Vec<Slot> = Vec::new();
        for (id, node) in &graph {
            let title = node["_meta"]["title"].as_str().unwrap_or_default();
            for word in title.split_whitespace() {
                let Some(mark) = word.strip_prefix('@') else {
                    continue;
                };
                let (name, target) = target(id, node, mark)?;
                let default = node["inputs"][&target.input].clone();
                match slots.iter_mut().find(|s| s.name == name) {
                    Some(slot) => {
                        if json_type(&slot.default) != json_type(&default) {
                            return Err(format!(
                                "The slot @{name} is on two inputs that take different things \
                                 ({} and {}).",
                                describe_target(&slot.targets[0]),
                                describe_target(&target)
                            ));
                        }
                        slot.targets.push(target);
                    }
                    None => slots.push(Slot {
                        name,
                        targets: vec![target],
                        default,
                    }),
                }
            }
        }
        if slots.is_empty() {
            return Err(
                "No node's title names a slot. Add @name to the title of each node whose input \
                 the model may set, as \"Positive @prompt\"."
                    .to_owned(),
            );
        }
        Ok(Workflow { graph, slots })
    }

    pub fn slot(&self, name: &str) -> Option<&Slot> {
        self.slots.iter().find(|s| s.name == name)
    }

    /// The node classes the workflow needs.
    pub fn classes(&self) -> Vec<&str> {
        let mut classes: Vec<&str> = self
            .graph
            .values()
            .filter_map(|node| node["class_type"].as_str())
            .collect();
        classes.sort_unstable();
        classes.dedup();
        classes
    }

    /// What each slot takes, as ComfyUI's `/object_info` says; an error names a node class or
    /// input ComfyUI doesn't have.
    pub fn kinds(&self, info: &Value) -> Result<Vec<Kind>, String> {
        let missing: Vec<&str> = self
            .classes()
            .into_iter()
            .filter(|class| info.get(*class).is_none())
            .collect();
        if !missing.is_empty() {
            return Err(format!(
                "ComfyUI doesn't have the node{} {}: the workflow needs a custom node that isn't \
                 installed.",
                if missing.len() == 1 { "" } else { "s" },
                missing.join(", ")
            ));
        }
        self.slots
            .iter()
            .map(|slot| {
                if lora_entries(&slot.default).is_some() {
                    check_installed(info, &slot.name, &slot.default)?;
                    return Ok(Kind::Loras(slot.default.clone()));
                }
                let target = &slot.targets[0];
                let spec = input_spec(info, &target.class, &target.input).ok_or_else(|| {
                    format!(
                        "ComfyUI's {} has no input {} (the slot @{}).",
                        target.class, target.input, slot.name
                    )
                })?;
                kind_of(spec).ok_or_else(|| {
                    format!(
                        "The slot @{} is {}, which takes another node's output, not a value.",
                        slot.name,
                        describe_target(target)
                    )
                })
            })
            .collect()
    }

    /// A copy of the graph with `values` set in its slots, each checked against what the slot
    /// takes (`kinds`, in the order of the slots) and Nektar's caps; a slot left out keeps the
    /// file's value.
    pub fn fill(&self, kinds: &[Kind], values: &Map<String, Value>) -> Result<Filled, String> {
        if let Some(unknown) = values.keys().find(|name| self.slot(name).is_none()) {
            let names: Vec<&str> = self.slots.iter().map(|s| s.name.as_str()).collect();
            return Err(format!(
                "The workflow has no slot \"{unknown}\". Its slots are {}.",
                names.join(", ")
            ));
        }
        let mut graph = self.graph.clone();
        let mut set = Map::new();
        for (slot, kind) in self.slots.iter().zip(kinds) {
            let given = values.get(&slot.name);
            let value = match given {
                Some(value) => check(&slot.name, kind, value)?,
                None => slot.default.clone(),
            };
            let value = if is_seed(&slot.name) && value.as_i64() == Some(RANDOM_SEED) {
                json!(random_seed(kind))
            } else {
                value
            };
            for target in &slot.targets {
                let inputs = &mut graph[&target.node]["inputs"];
                inputs[&target.input] = value.clone();
                // LoraManager's text box, as its editor would show the list
                if matches!(kind, Kind::Loras(_)) && inputs["text"].is_string() {
                    inputs["text"] = json!(lora_tags(&value));
                }
            }
            if given.is_some() && matches!(kind, Kind::Loras(_)) {
                set.insert(slot.name.clone(), Value::Object(active_loras(&value)));
            } else if given.is_some() || is_seed(&slot.name) {
                set.insert(slot.name.clone(), value);
            }
        }
        check_caps(&graph)?;
        Ok(Filled { graph, set })
    }

    /// Takes out of `graph` the nodes of the picture slots `left`, as bypassing them in
    /// ComfyUI's editor would: an input that took a node's output is dropped where it is
    /// optional. A node that needed it goes too only when it has no other connection, as one
    /// that only scaled or encoded the picture; one that has others stays, and the workflow is
    /// refused rather than run without the picture it needs.
    pub fn leave_out(
        &self,
        graph: &mut Map<String, Value>,
        left: &[&str],
        info: &Value,
    ) -> Result<(), String> {
        let mut gone: Vec<String> = Vec::new();
        for name in left {
            for target in self
                .slot(name)
                .map(|s| s.targets.as_slice())
                .unwrap_or_default()
            {
                if graph.remove(&target.node).is_some() {
                    gone.push(target.node.clone());
                }
            }
        }
        let from_gone = |value: &Value, gone: &[String]| {
            is_link(value) && gone.iter().any(|id| value[0] == json!(id))
        };
        // until no input takes the output of a node that's gone
        while let Some((id, input)) = graph.iter().find_map(|(id, node)| {
            let inputs = node["inputs"].as_object()?;
            let (input, _) = inputs.iter().find(|(_, value)| from_gone(value, &gone))?;
            Some((id.clone(), input.clone()))
        }) {
            let node = &graph[&id];
            let class = node["class_type"].as_str().unwrap_or_default().to_owned();
            let inputs = node["inputs"].as_object().expect("checked");
            if info[&class]["input"]["optional"].get(&input).is_some() {
                graph[&id]["inputs"]
                    .as_object_mut()
                    .expect("checked")
                    .remove(&input);
            } else if inputs
                .values()
                .all(|value| !is_link(value) || from_gone(value, &gone))
            {
                graph.remove(&id);
                gone.push(id);
            } else {
                return Err(format!(
                    "Left out, {} leaves {class} (node {id}) without its {input}, which it \
                     needs: give {} a picture.",
                    left.join(" and "),
                    if left.len() == 1 { left[0] } else { "each" }
                ));
            }
        }
        Ok(())
    }

    /// The slots that take a picture from the chat, by name.
    pub fn picture_slots<'a>(&'a self, kinds: &[Kind]) -> Vec<&'a str> {
        self.slots
            .iter()
            .zip(kinds)
            .filter(|(_, kind)| matches!(kind, Kind::Picture))
            .map(|(slot, _)| slot.name.as_str())
            .collect()
    }

    /// The slots as the skill editor and the model are told of them: "prompt (text), steps
    /// (whole number, 1 to 10000)". Without `kinds` (ComfyUI not reached), by the file's values.
    pub fn summary(&self, kinds: Option<&[Kind]>) -> String {
        let parts: Vec<String> = self
            .slots
            .iter()
            .enumerate()
            .map(|(i, slot)| {
                let what = match kinds.and_then(|kinds| kinds.get(i)) {
                    Some(kind) => kind_text(kind),
                    None => match &slot.default {
                        lora if lora_entries(lora).is_some() => {
                            kind_text(&Kind::Loras(lora.clone()))
                        }
                        Value::String(_) => "text".to_owned(),
                        Value::Bool(_) => "yes or no".to_owned(),
                        Value::Number(n) if n.is_i64() || n.is_u64() => "whole number".to_owned(),
                        Value::Number(_) => "number".to_owned(),
                        _ => "a value".to_owned(),
                    },
                };
                format!("{} ({what})", slot.name)
            })
            .collect();
        parts.join(", ")
    }
}

/// The slot a title's `@mark` names on node `id`, and the input it sets.
fn target(id: &str, node: &Value, mark: &str) -> Result<(String, Target), String> {
    let (name, input) = match mark.split_once('=') {
        Some((name, input)) => (name, Some(input)),
        None => (mark, None),
    };
    let class = node["class_type"].as_str().unwrap_or_default();
    let valid = name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if !valid {
        return Err(format!(
            "The slot @{name} on node {id} ({class}): a slot's name is lowercase letters, digits \
             and _, starting with a letter."
        ));
    }
    let inputs = node["inputs"].as_object().expect("checked");
    let is_value = |value: &Value| !is_link(value);
    let input = match input {
        Some(input) => input.to_owned(),
        None if inputs.contains_key(name) => name.to_owned(),
        None => {
            let values: Vec<&String> = inputs
                .iter()
                .filter(|(_, value)| is_value(value))
                .map(|(input, _)| input)
                .collect();
            match values.as_slice() {
                [only] => (*only).clone(),
                _ => {
                    return Err(format!(
                        "Node {id} ({class}) has no input {name} and more than one that takes a \
                         value: say which with @{name}=input."
                    ));
                }
            }
        }
    };
    let target = Target {
        node: id.to_owned(),
        class: class.to_owned(),
        input,
    };
    match inputs.get(&target.input) {
        None => Err(format!(
            "Node {id} ({class}) has no input {} (the slot @{name}).",
            target.input
        )),
        Some(value) if !is_value(value) => Err(format!(
            "The slot @{name} is {}, which is linked to another node.",
            describe_target(&target)
        )),
        Some(_) => Ok((name.to_owned(), target)),
    }
}

/// An input linked to another node's output: `["4", 0]`.
fn is_link(value: &Value) -> bool {
    matches!(
        value.as_array().map(Vec::as_slice),
        Some([Value::String(_), Value::Number(_)])
    )
}

fn json_type(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn describe_target(target: &Target) -> String {
    format!(
        "{}'s {} on node {}",
        target.class, target.input, target.node
    )
}

/// An input's spec in `/object_info`: `[type, options]`, required or optional.
fn input_spec<'a>(info: &'a Value, class: &str, input: &str) -> Option<&'a Value> {
    let inputs = &info[class]["input"];
    inputs["required"]
        .get(input)
        .or_else(|| inputs["optional"].get(input))
}

/// What an input takes, from its spec; none for one that takes another node's output.
fn kind_of(spec: &Value) -> Option<Kind> {
    let options = &spec[1];
    // a list of the input folder's files that ComfyUI's editor can upload to: a picture
    if options["image_upload"] == true {
        return Some(Kind::Picture);
    }
    let names = |list: &Value| -> Option<Kind> {
        let names = list.as_array()?.iter().filter_map(Value::as_str);
        Some(Kind::Choice(names.map(str::to_owned).collect()))
    };
    match &spec[0] {
        // a list of names, as older ComfyUI gives them, or COMBO with them in its options
        list @ Value::Array(_) => names(list),
        Value::String(kind) => match kind.as_str() {
            "INT" => Some(Kind::Whole {
                min: options["min"].as_i64(),
                max: options["max"].as_i64(),
            }),
            "FLOAT" => Some(Kind::Number {
                min: options["min"].as_f64(),
                max: options["max"].as_f64(),
            }),
            "STRING" => Some(Kind::Text),
            "BOOLEAN" => Some(Kind::YesNo),
            "COMBO" => names(&options["options"]),
            _ => None,
        },
        _ => None,
    }
}

fn kind_text(kind: &Kind) -> String {
    let range = |min: String, max: String| match (min.is_empty(), max.is_empty()) {
        (false, false) => format!(", {min} to {max}"),
        (false, true) => format!(", at least {min}"),
        (true, false) => format!(", at most {max}"),
        (true, true) => String::new(),
    };
    let text = |value: Option<String>| value.unwrap_or_default();
    match kind {
        Kind::Whole { min, max } => format!(
            "whole number{}",
            range(
                text(min.map(|n| n.to_string())),
                text(max.map(|n| n.to_string()))
            )
        ),
        Kind::Number { min, max } => format!(
            "number{}",
            range(
                text(min.map(|n| n.to_string())),
                text(max.map(|n| n.to_string()))
            )
        ),
        Kind::Text => "text".to_owned(),
        Kind::YesNo => "yes or no".to_owned(),
        // a list the model can choose from, unless it is a long one (every checkpoint there is)
        Kind::Choice(names) if names.join(", ").len() <= MAX_CHOICES_TEXT => {
            format!("one of {}", names.join(", "))
        }
        Kind::Choice(names) => format!("one of {} names ComfyUI has", names.len()),
        Kind::Picture => "a picture from this chat, by its label, as \"picture 3f9a2c\"; left \
                          out, its node is bypassed"
            .to_owned(),
        Kind::Loras(list) => {
            let names = lora_names(list);
            if names.is_empty() {
                "LoRAs, but the workflow names none to choose from".to_owned()
            } else {
                format!(
                    "LoRAs to switch on, each by name with a strength from -{MAX_LORA_STRENGTH} \
                     to {MAX_LORA_STRENGTH}, the others off ({{}} for none): {}",
                    names.join(", ")
                )
            }
        }
    }
}

fn is_seed(name: &str) -> bool {
    name == "seed" || name == "noise_seed"
}

/// A random seed within what the slot takes.
fn random_seed(kind: &Kind) -> i64 {
    let (min, max) = match kind {
        Kind::Whole { min, max } => (min.unwrap_or(0).max(0), max.unwrap_or(i64::MAX)),
        _ => (0, i64::MAX),
    };
    // a seed a person can type again: up to 2^48
    let max = max.min(1 << 48);
    if max <= min {
        return min;
    }
    min + (rand::random::<u64>() % (max - min) as u64) as i64
}

/// A value the model gave for slot `name`, as the slot takes it, or why it can't be.
fn check(name: &str, kind: &Kind, value: &Value) -> Result<Value, String> {
    let wrong = |what: &str| Err(format!("The slot {name} takes {what}."));
    match kind {
        Kind::Whole { min, max } => {
            let Some(n) = value.as_i64() else {
                return wrong("a whole number");
            };
            if is_seed(name) && n == RANDOM_SEED {
                return Ok(json!(n));
            }
            if min.is_some_and(|min| n < min) || max.is_some_and(|max| n > max) {
                return wrong(&kind_text(kind));
            }
            if name == "batch_size" && n as u64 > MAX_BATCH {
                return Err(format!("At most {MAX_BATCH} pictures a run."));
            }
            Ok(json!(n))
        }
        Kind::Number { min, max } => {
            let Some(n) = value.as_f64() else {
                return wrong("a number");
            };
            if min.is_some_and(|min| n < min) || max.is_some_and(|max| n > max) {
                return wrong(&kind_text(kind));
            }
            Ok(json!(n))
        }
        Kind::Text => {
            let Some(text) = value.as_str() else {
                return wrong("text");
            };
            if text.chars().count() > MAX_TEXT {
                return Err(format!(
                    "The slot {name} takes at most {MAX_TEXT} characters."
                ));
            }
            Ok(json!(text))
        }
        Kind::YesNo => match value {
            Value::Bool(_) => Ok(value.clone()),
            _ => wrong("true or false"),
        },
        Kind::Choice(names) => match value.as_str().and_then(|value| choice(names, value)) {
            Some(choice) => Ok(json!(choice)),
            None => wrong(&kind_text(kind)),
        },
        Kind::Loras(list) => switch_loras(name, list, value),
        // the label is made the picture's name in ComfyUI before it is checked (turns/run.rs)
        Kind::Picture => match value.as_str() {
            Some(uploaded) if uploaded.starts_with(&format!("{UPLOAD_FOLDER}/")) => {
                Ok(json!(uploaded))
            }
            _ => wrong("a picture from this chat, by its label, as \"picture 3f9a2c\""),
        },
    }
}

/// The entries of a LoraManager LoRA list: `{"__value__": [...]}`, or the list itself, each with
/// a name.
fn lora_entries(value: &Value) -> Option<&Vec<Value>> {
    let list = value.get("__value__").unwrap_or(value).as_array()?;
    list.iter()
        .all(|entry| entry["name"].is_string())
        .then_some(list)
}

fn lora_names(list: &Value) -> Vec<String> {
    lora_entries(list)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry["name"].as_str().map(str::to_owned))
        .collect()
}

/// A LoRA's name as it can be compared: without its folder and extension, in lower case.
fn lora_key(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let stem = [".safetensors", ".ckpt", ".pt", ".bin"]
        .iter()
        .find_map(|ext| {
            base.len()
                .checked_sub(ext.len())
                .filter(|&at| base[at..].eq_ignore_ascii_case(ext))
                .map(|at| &base[..at])
        })
        .unwrap_or(base);
    stem.to_lowercase()
}

/// That ComfyUI has each LoRA a list names, as its LoRA loader lists them (when it does).
fn check_installed(info: &Value, slot: &str, list: &Value) -> Result<(), String> {
    let Some(installed) =
        input_spec(info, "LoraLoader", "lora_name").and_then(|spec| match kind_of(spec) {
            Some(Kind::Choice(names)) => Some(names),
            _ => None,
        })
    else {
        return Ok(());
    };
    let installed: Vec<String> = installed.iter().map(|name| lora_key(name)).collect();
    let missing: Vec<String> = lora_names(list)
        .into_iter()
        .filter(|name| !installed.contains(&lora_key(name)))
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "ComfyUI doesn't have the LoRA{} {} (in the slot @{slot}).",
            if missing.len() == 1 { "" } else { "s" },
            missing.join(", ")
        ))
    }
}

/// The LoRA list with those `value` names switched on at their strengths, and the others off.
/// `value` is `{"name": 0.6}`, or text with `<lora:name:0.6>` in it.
fn switch_loras(slot: &str, list: &Value, value: &Value) -> Result<Value, String> {
    let wanted: Vec<(String, Value)> = match value {
        Value::Object(map) => map
            .iter()
            .map(|(name, s)| (name.clone(), s.clone()))
            .collect(),
        Value::String(text) => lora_tag_values(text),
        _ => {
            return Err(format!(
                "The slot {slot} takes the LoRAs to switch on, as {{\"name\": strength}}."
            ));
        }
    };
    let names = lora_names(list);
    let mut switched = list.clone();
    let entries = match switched.get_mut("__value__") {
        Some(inner) => inner.as_array_mut(),
        None => switched.as_array_mut(),
    }
    .expect("a LoRA list");
    for entry in entries.iter_mut() {
        entry["active"] = json!(false);
    }
    for (name, strength) in wanted {
        let Some(entry) = entries
            .iter_mut()
            .find(|entry| lora_key(entry["name"].as_str().unwrap_or("")) == lora_key(&name))
        else {
            return Err(format!(
                "The slot {slot} has no LoRA \"{name}\". Its LoRAs are {}.",
                names.join(", ")
            ));
        };
        let Some(strength) = strength.as_f64().filter(|s| s.abs() <= MAX_LORA_STRENGTH) else {
            return Err(format!(
                "The LoRA {name} takes a strength from -{MAX_LORA_STRENGTH} to \
                 {MAX_LORA_STRENGTH}."
            ));
        };
        entry["active"] = json!(true);
        entry["strength"] = json!(strength);
        entry["clipStrength"] = json!(strength);
    }
    Ok(switched)
}

/// The `<lora:name:strength>` tags in a text, as names and strengths (a strength that isn't a
/// number is kept as given, for the check to refuse).
fn lora_tag_values(text: &str) -> Vec<(String, Value)> {
    text.split("<lora:")
        .skip(1)
        .filter_map(|tag| {
            let tag = &tag[..tag.find('>')?];
            let mut parts = tag.split(':');
            let name = parts.next()?.trim().to_owned();
            let strength = parts.next().unwrap_or("1").trim();
            let strength = strength
                .parse::<f64>()
                .map_or_else(|_| json!(strength), |s| json!(s));
            Some((name, strength))
        })
        .collect()
}

/// The LoRAs a list has on, by name, with their strengths.
fn active_loras(list: &Value) -> Map<String, Value> {
    lora_entries(list)
        .into_iter()
        .flatten()
        .filter(|entry| entry["active"] == true)
        .filter_map(|entry| {
            Some((
                entry["name"].as_str()?.to_owned(),
                entry["strength"].clone(),
            ))
        })
        .collect()
}

/// The LoRAs a list has on, as LoraManager's text box writes them.
fn lora_tags(list: &Value) -> String {
    active_loras(list)
        .iter()
        .map(|(name, strength)| format!("<lora:{name}:{:.2}>", strength.as_f64().unwrap_or(1.0)))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The name a value means: the name itself, or the one name it begins, as "4:3" is
/// "4:3 (Classic Landscape)".
fn choice<'a>(names: &'a [String], value: &str) -> Option<&'a str> {
    let value = value.trim();
    if let Some(name) = names.iter().find(|n| *n == value) {
        return Some(name);
    }
    let begun: Vec<&String> = names
        .iter()
        .filter(|n| !value.is_empty() && n.starts_with(&format!("{value} ")))
        .collect();
    match begun.as_slice() {
        [only] => Some(only),
        _ => None,
    }
}

/// Nektar's caps on the graph as it will run: the size of a picture on any node that has a
/// width and a height, and how many a run makes.
fn check_caps(graph: &Map<String, Value>) -> Result<(), String> {
    for node in graph.values() {
        let inputs = &node["inputs"];
        if let (Some(width), Some(height)) = (inputs["width"].as_u64(), inputs["height"].as_u64())
            && width * height > MAX_PIXELS
        {
            return Err(format!(
                "{width}×{height} is too large: at most {} megapixels.",
                MAX_PIXELS >> 20
            ));
        }
        if inputs["batch_size"].as_u64().is_some_and(|n| n > MAX_BATCH) {
            return Err(format!("At most {MAX_BATCH} pictures a run."));
        }
    }
    Ok(())
}

/// What a file is, if it is a ComfyUI workflow: its slots, as ComfyUI says they take (`info`), or
/// as the file's values suggest when ComfyUI can't be asked (`info` is why); or what is wrong
/// with it. None for a file that isn't meant as one.
pub fn recognize(bytes: &[u8], info: Result<&Value, &str>) -> Option<Result<String, String>> {
    let value: Value = serde_json::from_slice(bytes).ok()?;
    let graph = value.as_object()?;
    let editor_form = graph.contains_key("nodes") && graph.contains_key("links");
    let api_form = graph.values().any(|node| node["class_type"].is_string());
    if !editor_form && !api_form {
        return None;
    }
    let workflow = match Workflow::read(bytes) {
        Ok(workflow) => workflow,
        Err(why) => return Some(Err(why)),
    };
    Some(match info {
        Ok(info) => workflow
            .kinds(info)
            .map(|kinds| workflow.summary(Some(&kinds))),
        Err(why) => Ok(format!(
            "{} ({why}, so what each slot takes is a guess from the file)",
            workflow.summary(None)
        )),
    })
}

/// How long ComfyUI's `/object_info` is kept before it is asked again.
const INFO_KEPT: Duration = Duration::from_secs(10 * 60);
/// How long a question to ComfyUI may take; `/object_info` is large.
const ASK_TIMEOUT: Duration = Duration::from_secs(20);
/// How often a job's state is asked while it waits or runs.
const POLL: Duration = Duration::from_secs(1);
/// Most of ComfyUI's errors the model is given, in characters.
const MAX_ERROR: usize = 2000;
/// The longest list of choices the model is given, in characters: a picture's aspect ratios fit,
/// every checkpoint there is doesn't.
const MAX_CHOICES_TEXT: usize = 1200;

/// Where a job is: waiting behind others, running, or done.
#[derive(Debug, Clone, PartialEq)]
pub enum JobState {
    Queued { ahead: usize },
    Running,
    Done,
}

/// What ComfyUI says of a job as it runs, over its websocket.
#[derive(Debug, Clone, PartialEq)]
pub enum Progress {
    /// it started on a node, by its id in the graph
    Node(String),
    /// the node's steps (a sampler's), so many of so many
    Steps { done: u64, of: u64 },
    /// a preview of the picture being made
    Preview(Preview),
}

/// A preview of a picture being made, as a sampler sends it.
#[derive(Debug, Clone, PartialEq)]
pub struct Preview {
    pub from: PreviewFrom,
    /// "image/jpeg" or "image/png"
    pub mime: String,
    /// the picture, in base64
    pub data: String,
}

/// What sent a preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewFrom {
    /// KJNodes' Model Preview Override, in a workflow that has it
    Kj,
    /// ComfyUI itself, when it runs with a preview method
    Comfy,
}

/// The node of KJNodes that sends its own previews, and stops ComfyUI's while it does.
pub const KJ_PREVIEW_NODE: &str = "ModelPreviewOverrideKJ";

/// ComfyUI's websocket, as it tells what its jobs are doing: each job's id with what it did.
/// The connection closes when this goes.
pub struct Following {
    events: tokio::sync::mpsc::UnboundedReceiver<(String, Progress)>,
    task: tokio::task::JoinHandle<()>,
}

impl Following {
    /// What a job did next; None once the websocket has closed.
    pub async fn next(&mut self) -> Option<(String, Progress)> {
        self.events.recv().await
    }
}

impl Drop for Following {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// What a websocket message from ComfyUI says of a job, if it says anything Nektar shows.
fn progress_of(message: &str) -> Option<(String, Progress)> {
    let message: Value = serde_json::from_str(message).ok()?;
    let data = &message["data"];
    let job = data["prompt_id"].as_str()?.to_owned();
    let progress = match message["type"].as_str()? {
        "executing" => Progress::Node(data["node"].as_str()?.to_owned()),
        "progress" => Progress::Steps {
            done: data["value"].as_u64()?,
            of: data["max"].as_u64()?,
        },
        _ => return None,
    };
    Some((job, progress))
}

/// The preview in a websocket message from KJNodes' Model Preview Override: a picture of the
/// sampler's step. Its first message, before the first step, has no picture type and is passed by.
fn kj_preview(message: &str) -> Option<Preview> {
    let message: Value = serde_json::from_str(message).ok()?;
    if message["type"] != "kj_preview_override" {
        return None;
    }
    let data = &message["data"];
    let mime = data["mime"].as_str().filter(|m| m.starts_with("image/"))?;
    let image = data["image"].as_str().filter(|i| !i.is_empty())?;
    Some(Preview {
        from: PreviewFrom::Kj,
        mime: mime.to_owned(),
        data: image.to_owned(),
    })
}

/// The preview in a binary websocket message from ComfyUI, with the job it names, if it names
/// one. Each starts with its kind, a big-endian u32: 1, then the picture's type (1 JPEG, 2 PNG)
/// and the picture; or 4, then the length of a JSON object of what it is, the object, and the
/// picture.
fn comfy_preview(bytes: &[u8]) -> Option<(Option<String>, Preview)> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let word = |at: usize| -> Option<usize> {
        let word: [u8; 4] = bytes.get(at..at + 4)?.try_into().ok()?;
        Some(u32::from_be_bytes(word) as usize)
    };
    let (job, mime, image) = match word(0)? {
        1 => {
            let mime = match word(4)? {
                1 => "image/jpeg",
                2 => "image/png",
                _ => return None,
            };
            (None, mime.to_owned(), bytes.get(8..)?)
        }
        4 => {
            let end = 8usize.checked_add(word(4)?)?;
            let about: Value = serde_json::from_slice(bytes.get(8..end)?).ok()?;
            let mime = about["image_type"]
                .as_str()
                .unwrap_or("image/jpeg")
                .to_owned();
            let job = about["prompt_id"].as_str().map(str::to_owned);
            (job, mime, bytes.get(end..)?)
        }
        _ => return None,
    };
    if image.is_empty() {
        return None;
    }
    let preview = Preview {
        from: PreviewFrom::Comfy,
        mime,
        data: STANDARD.encode(image),
    };
    Some((job, preview))
}

/// A node's name as the step shows it: its title without the slots' marks, else its class.
pub fn node_name(graph: &Map<String, Value>, id: &str) -> String {
    let Some(node) = graph.get(id) else {
        return id.to_owned();
    };
    let title: Vec<&str> = node["_meta"]["title"]
        .as_str()
        .unwrap_or("")
        .split_whitespace()
        .filter(|word| !word.starts_with('@'))
        .collect();
    if title.is_empty() {
        node["class_type"].as_str().unwrap_or(id).to_owned()
    } else {
        title.join(" ")
    }
}

/// How long the websocket may take to open: without it, a job is only polled.
const CONNECT_LIMIT: Duration = Duration::from_secs(5);

/// A picture a job made, as ComfyUI keeps it.
#[derive(Debug, Clone, PartialEq)]
pub struct Made {
    pub filename: String,
    pub bytes: Vec<u8>,
}

/// ComfyUI, as the server asks it: what it has, and the jobs it runs. Only these paths are asked:
/// `/object_info`, `/prompt`, `/queue`, `/history/{id}`, `/view`, `/interrupt` and the websocket
/// `/ws`; the address is the one in the settings, never the model's.
pub struct Comfy {
    client: reqwest::Client,
    /// `/object_info`, by the address it came from, and when
    info: Mutex<Option<(String, Instant, Arc<Value>)>>,
    /// how often a job's state is asked
    poll: Duration,
}

impl Default for Comfy {
    fn default() -> Self {
        Comfy {
            client: reqwest::Client::default(),
            info: Mutex::default(),
            poll: POLL,
        }
    }
}

impl Comfy {
    /// What ComfyUI's nodes take, kept for a while.
    pub async fn object_info(&self, base: &str) -> Result<Arc<Value>, String> {
        if let Some((from, at, info)) = self.info.lock().unwrap().as_ref()
            && from == base
            && at.elapsed() < INFO_KEPT
        {
            return Ok(info.clone());
        }
        let info = Arc::new(self.get(base, "/object_info").await?);
        *self.info.lock().unwrap() = Some((base.to_owned(), Instant::now(), info.clone()));
        Ok(info)
    }

    /// Follows what ComfyUI tells `client_id` of its jobs, over its websocket: opened before the
    /// job is queued, so nothing is missed.
    pub async fn follow(&self, base: &str, client_id: &str) -> Result<Following, String> {
        use futures_util::StreamExt;
        use tokio_tungstenite::tungstenite::Message;
        let mut address = reqwest::Url::parse(&url(base, "/ws")).map_err(|e| e.to_string())?;
        let scheme = if address.scheme() == "https" {
            "wss"
        } else {
            "ws"
        };
        address
            .set_scheme(scheme)
            .map_err(|()| "ComfyUI's address can't take a websocket".to_owned())?;
        address.query_pairs_mut().append_pair("clientId", client_id);
        let connecting = tokio_tungstenite::connect_async(address.as_str());
        let (mut socket, _) = tokio::time::timeout(CONNECT_LIMIT, connecting)
            .await
            .map_err(|_| "ComfyUI's websocket didn't open".to_owned())?
            .map_err(|e| format!("ComfyUI's websocket didn't open: {e}"))?;
        let (tx, events) = tokio::sync::mpsc::unbounded_channel();
        let task = tokio::spawn(async move {
            // the job last named: previews don't name theirs, and ComfyUI runs one at a time
            let mut job: Option<String> = None;
            while let Some(Ok(message)) = socket.next().await {
                let event = match message {
                    Message::Text(text) => match progress_of(&text) {
                        Some((named, progress)) => {
                            job = Some(named.clone());
                            Some((named, progress))
                        }
                        None => kj_preview(&text)
                            .and_then(|preview| Some((job.clone()?, Progress::Preview(preview)))),
                    },
                    Message::Binary(bytes) => comfy_preview(&bytes).and_then(|(named, preview)| {
                        Some((named.or_else(|| job.clone())?, Progress::Preview(preview)))
                    }),
                    _ => None,
                };
                if let Some(event) = event
                    && tx.send(event).is_err()
                {
                    break;
                }
            }
        });
        Ok(Following { events, task })
    }

    /// Queues `graph`; answers the job's id, or ComfyUI's reasons for refusing it.
    pub async fn submit(
        &self,
        base: &str,
        graph: &Map<String, Value>,
        client_id: &str,
    ) -> Result<String, String> {
        let response = self
            .post(
                base,
                "/prompt",
                &json!({"prompt": graph, "client_id": client_id}),
            )
            .await
            .map_err(unreachable)?;
        let ok = response.status().is_success();
        let body: Value = serde_json::from_slice(&response.bytes().await.map_err(unreachable)?)
            .unwrap_or(Value::Null);
        match body["prompt_id"].as_str() {
            Some(id) if ok => Ok(id.to_owned()),
            _ => Err(refusal(&body)),
        }
    }

    /// Puts a picture in ComfyUI's input folder, in [`UPLOAD_FOLDER`], as `name`; answers the
    /// name a Load Image node takes, "nektar/name". The same name again replaces the file, which
    /// is the same picture: Nektar names an upload by its hash.
    pub async fn upload(
        &self,
        base: &str,
        name: &str,
        mime: &str,
        bytes: Vec<u8>,
    ) -> Result<String, String> {
        let part = reqwest::multipart::Part::bytes(bytes)
            .file_name(name.to_owned())
            .mime_str(mime)
            .map_err(|error| {
                format!("The picture's type {mime} is not one ComfyUI takes: {error}")
            })?;
        let form = reqwest::multipart::Form::new()
            .part("image", part)
            .text("type", "input")
            .text("subfolder", UPLOAD_FOLDER)
            .text("overwrite", "true");
        let response = self
            .client
            .post(url(base, "/upload/image"))
            .multipart(form)
            .timeout(ASK_TIMEOUT)
            .send()
            .await
            .map_err(unreachable)?;
        let ok = response.status().is_success();
        let body: Value = serde_json::from_slice(&response.bytes().await.map_err(unreachable)?)
            .unwrap_or(Value::Null);
        match (ok, body["name"].as_str()) {
            (true, Some(stored)) => {
                let folder = body["subfolder"].as_str().unwrap_or(UPLOAD_FOLDER);
                Ok(if folder.is_empty() {
                    stored.to_owned()
                } else {
                    format!("{folder}/{stored}")
                })
            }
            _ => Err(format!(
                "ComfyUI didn't take the picture: {}",
                refusal(&body)
            )),
        }
    }

    /// Where job `id` is now.
    pub async fn state(&self, base: &str, id: &str) -> Result<JobState, String> {
        let history = self.get(base, &format!("/history/{id}")).await?;
        // in the history once it has ended, done or failed
        if history.get(id).is_some() {
            return Ok(JobState::Done);
        }
        let queue = self.get(base, "/queue").await?;
        let has = |list: &Value| {
            list.as_array()
                .map(|jobs| jobs.iter().position(|job| job[1] == id))
        };
        if has(&queue["queue_running"]).flatten().is_some() {
            return Ok(JobState::Running);
        }
        if let Some(Some(at)) = has(&queue["queue_pending"]) {
            let running = queue["queue_running"].as_array().map_or(0, Vec::len);
            return Ok(JobState::Queued {
                ahead: at + running,
            });
        }
        // between the queue and the history: ask again
        Ok(JobState::Running)
    }

    /// Waits for job `id` to end, telling `progress` where it is as that changes, for at most
    /// `limit`. Answers its pictures, or why it made none.
    pub async fn wait(
        &self,
        base: &str,
        id: &str,
        limit: Duration,
        mut progress: impl FnMut(&JobState),
    ) -> Result<Vec<Made>, String> {
        let start = Instant::now();
        let mut last = None;
        loop {
            let state = self.state(base, id).await?;
            if state == JobState::Done {
                return self.pictures(base, id).await;
            }
            if last.as_ref() != Some(&state) {
                progress(&state);
                last = Some(state);
            }
            if start.elapsed() > limit {
                self.cancel(base, id).await;
                return Err(format!(
                    "The picture took longer than {} minutes and was stopped.",
                    limit.as_secs() / 60
                ));
            }
            tokio::time::sleep(self.poll).await;
        }
    }

    /// The pictures job `id` made, or why it made none.
    async fn pictures(&self, base: &str, id: &str) -> Result<Vec<Made>, String> {
        let history = self.get(base, &format!("/history/{id}")).await?;
        let job = &history[id];
        if job["status"]["status_str"] == "error" {
            return Err(failure(&job["status"]["messages"]));
        }
        let mut made = Vec::new();
        let outputs = job["outputs"].as_object().into_iter().flatten();
        for (_, output) in outputs {
            let images = output["images"].as_array().into_iter().flatten();
            for image in images.filter(|image| image["type"] == "output") {
                let filename = image["filename"].as_str().unwrap_or_default();
                let subfolder = image["subfolder"].as_str().unwrap_or_default();
                let view = reqwest::Url::parse_with_params(
                    &url(base, "/view"),
                    [
                        ("filename", filename),
                        ("subfolder", subfolder),
                        ("type", "output"),
                    ],
                )
                .map_err(|e| e.to_string())?;
                let response = self
                    .client
                    .get(view)
                    .timeout(ASK_TIMEOUT)
                    .send()
                    .await
                    .and_then(reqwest::Response::error_for_status)
                    .map_err(unreachable)?;
                let bytes = response.bytes().await.map_err(unreachable)?;
                made.push(Made {
                    filename: filename.to_owned(),
                    bytes: bytes.to_vec(),
                });
            }
        }
        if made.is_empty() {
            return Err(
                "The workflow ran but ComfyUI reported no saved picture: it needs a Save Image \
                 node, or a save node that shows what it saved (as Image Saver's show_preview)."
                    .into(),
            );
        }
        Ok(made)
    }

    /// Stops job `id`: takes it off the queue if it waits, stops it if it runs. ComfyUI's own
    /// answer doesn't matter: the job is let go either way.
    pub async fn cancel(&self, base: &str, id: &str) {
        let running = matches!(self.state(base, id).await, Ok(JobState::Running));
        let (path, body) = if running {
            ("/interrupt", json!({"prompt_id": id}))
        } else {
            ("/queue", json!({"delete": [id]}))
        };
        let _ = self.post(base, path, &body).await;
    }

    async fn post(
        &self,
        base: &str,
        path: &str,
        body: &Value,
    ) -> Result<reqwest::Response, reqwest::Error> {
        self.client
            .post(url(base, path))
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body.to_string())
            .timeout(ASK_TIMEOUT)
            .send()
            .await
    }

    async fn get(&self, base: &str, path: &str) -> Result<Value, String> {
        let response = self
            .client
            .get(url(base, path))
            .timeout(ASK_TIMEOUT)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(unreachable)?;
        let bytes = response.bytes().await.map_err(unreachable)?;
        serde_json::from_slice(&bytes)
            .map_err(|_| format!("ComfyUI's answer to {path} isn't JSON."))
    }
}

fn url(base: &str, path: &str) -> String {
    format!("{}{path}", base.trim_end_matches('/'))
}

fn unreachable(error: reqwest::Error) -> String {
    format!("ComfyUI didn't answer: {error}")
}

/// Why ComfyUI refused a job: its error, and each node's.
fn refusal(body: &Value) -> String {
    let mut lines = Vec::new();
    if let Some(message) = body["error"]["message"].as_str() {
        let details = body["error"]["details"].as_str().unwrap_or_default();
        lines.push(if details.is_empty() {
            message.to_owned()
        } else {
            format!("{message}: {details}")
        });
    }
    for (node, errors) in body["node_errors"].as_object().into_iter().flatten() {
        let class = errors["class_type"].as_str().unwrap_or_default();
        for error in errors["errors"].as_array().into_iter().flatten() {
            let message = error["message"].as_str().unwrap_or_default();
            let details = error["details"].as_str().unwrap_or_default();
            lines.push(
                format!("Node {node} ({class}): {message} {details}")
                    .trim_end()
                    .to_owned(),
            );
        }
    }
    if lines.is_empty() {
        lines.push("ComfyUI refused the workflow.".to_owned());
    }
    crate::turns::request::cut(&lines.join("\n"), MAX_ERROR)
}

/// Why a job failed, from its history's messages.
fn failure(messages: &Value) -> String {
    let error = messages
        .as_array()
        .into_iter()
        .flatten()
        .find(|m| m[0] == "execution_error")
        .map(|m| &m[1]);
    let text = match error {
        Some(error) => format!(
            "The workflow failed in node {} ({}): {}",
            error["node_id"].as_str().unwrap_or("?"),
            error["node_type"].as_str().unwrap_or("?"),
            error["exception_message"].as_str().unwrap_or("").trim()
        ),
        None => "The workflow failed.".to_owned(),
    };
    crate::turns::request::cut(&text, MAX_ERROR)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A text-to-picture workflow in API form, its slots marked.
    fn portrait() -> Value {
        json!({
            "3": {"class_type": "KSampler", "_meta": {"title": "Sampler @seed @steps"},
                  "inputs": {"seed": 42, "steps": 25, "cfg": 7.0, "sampler_name": "euler",
                             "model": ["4", 0], "positive": ["6", 0], "negative": ["7", 0],
                             "latent_image": ["5", 0]}},
            "4": {"class_type": "CheckpointLoaderSimple", "_meta": {"title": "Load Checkpoint"},
                  "inputs": {"ckpt_name": "sdxl.safetensors"}},
            "5": {"class_type": "EmptyLatentImage", "_meta": {"title": "Size @width @height"},
                  "inputs": {"width": 1024, "height": 1024, "batch_size": 1}},
            "6": {"class_type": "CLIPTextEncode", "_meta": {"title": "Positive @prompt"},
                  "inputs": {"text": "a cat", "clip": ["4", 1]}},
            "7": {"class_type": "CLIPTextEncode", "_meta": {"title": "@negative=text"},
                  "inputs": {"text": "blurry", "clip": ["4", 1]}},
            "9": {"class_type": "SaveImage", "_meta": {"title": "Save"},
                  "inputs": {"filename_prefix": "nektar", "images": ["8", 0]}},
        })
    }

    /// What ComfyUI's /object_info says of those nodes, in its newer form and its older.
    fn info() -> Value {
        json!({
            "KSampler": {"input": {"required": {
                "seed": ["INT", {"default": 0, "min": 0, "max": 18446744073709551615u64}],
                "steps": ["INT", {"default": 20, "min": 1, "max": 10000}],
                "cfg": ["FLOAT", {"min": 0.0, "max": 100.0}],
                "sampler_name": [["euler", "dpmpp_2m"]],
                "model": ["MODEL"]}}},
            "CheckpointLoaderSimple": {"input": {"required": {
                "ckpt_name": ["COMBO", {"options": ["sdxl.safetensors"]}]}}},
            "EmptyLatentImage": {"input": {"required": {
                "width": ["INT", {"min": 16, "max": 16384}],
                "height": ["INT", {"min": 16, "max": 16384}],
                "batch_size": ["INT", {"min": 1, "max": 4096}]}}},
            "CLIPTextEncode": {"input": {"required": {
                "text": ["STRING", {"multiline": true}], "clip": ["CLIP"]}}},
            "SaveImage": {"input": {"required": {"images": ["IMAGE"]}}},
        })
    }

    fn read(graph: &Value) -> Result<Workflow, String> {
        Workflow::read(graph.to_string().as_bytes())
    }

    #[test]
    fn slots_come_from_the_titles() {
        let workflow = read(&portrait()).unwrap();
        let names: Vec<&str> = workflow.slots.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            ["seed", "steps", "width", "height", "prompt", "negative"]
        );
        let prompt = workflow.slot("prompt").unwrap();
        assert_eq!(
            prompt.targets,
            [Target {
                node: "6".into(),
                class: "CLIPTextEncode".into(),
                input: "text".into()
            }]
        );
        assert_eq!(prompt.default, "a cat");
        assert_eq!(workflow.slot("negative").unwrap().targets[0].node, "7");
        assert_eq!(
            workflow.summary(None),
            "seed (whole number), steps (whole number), width (whole number), height (whole \
             number), prompt (text), negative (text)"
        );
    }

    #[test]
    fn one_name_on_two_nodes_sets_both() {
        let mut graph = portrait();
        graph["7"]["_meta"]["title"] = json!("@prompt");
        let workflow = read(&graph).unwrap();
        let prompt = workflow.slot("prompt").unwrap();
        assert_eq!(prompt.targets.len(), 2);
        let kinds = workflow.kinds(&info()).unwrap();
        let values = json!({"prompt": "a dog"});
        let filled = workflow
            .fill(&kinds, values.as_object().unwrap())
            .unwrap()
            .graph;
        assert_eq!(filled["6"]["inputs"]["text"], "a dog");
        assert_eq!(filled["7"]["inputs"]["text"], "a dog");

        // but not when they take different things
        graph["5"]["_meta"]["title"] = json!("@prompt=width");
        let error = read(&graph).unwrap_err();
        assert!(error.contains("take different things"), "{error}");
    }

    #[test]
    fn a_workflow_that_cant_run_says_why() {
        let error = |graph: Value| read(&graph).unwrap_err();
        assert!(error(json!({"nodes": [], "links": []})).contains("Export (API)"));
        assert!(error(json!({"3": {"inputs": {}}})).contains("API form"));
        assert!(error(json!({})).contains("no nodes"));
        assert!(Workflow::read(b"not json").unwrap_err().contains("JSON"));
        let mut graph = portrait();
        for node in ["3", "5", "6", "7"] {
            graph[node]["_meta"]["title"] = json!("Plain");
        }
        assert!(error(graph.clone()).contains("No node's title names a slot"));

        graph["6"]["_meta"]["title"] = json!("@clip");
        assert!(error(graph.clone()).contains("linked to another node"));
        graph["6"]["_meta"]["title"] = json!("@Prompt");
        assert!(error(graph.clone()).contains("lowercase"));
        // a KSampler has many values: the slot must say which
        graph["6"]["_meta"]["title"] = json!("Plain");
        graph["3"]["_meta"]["title"] = json!("@quality");
        assert!(error(graph.clone()).contains("@quality=input"));
        graph["3"]["_meta"]["title"] = json!("@quality=denoise");
        assert!(error(graph).contains("no input denoise"));
    }

    #[test]
    fn what_a_slot_takes_comes_from_comfyui() {
        let workflow = read(&portrait()).unwrap();
        let kinds = workflow.kinds(&info()).unwrap();
        assert_eq!(
            kinds[1],
            Kind::Whole {
                min: Some(1),
                max: Some(10000)
            }
        );
        assert_eq!(kinds[4], Kind::Text);
        assert_eq!(
            workflow.summary(Some(&kinds)),
            "seed (whole number, at least 0), steps (whole number, 1 to 10000), width (whole \
             number, 16 to 16384), height (whole number, 16 to 16384), prompt (text), negative \
             (text)"
        );

        let mut sampler = portrait();
        sampler["3"]["_meta"]["title"] = json!("@sampler=sampler_name @model");
        let error = read(&sampler).unwrap_err();
        assert!(error.contains("linked"), "{error}");
        sampler["3"]["_meta"]["title"] = json!("@sampler=sampler_name");
        let workflow = read(&sampler).unwrap();
        assert_eq!(
            workflow.kinds(&info()).unwrap()[0],
            Kind::Choice(vec!["euler".into(), "dpmpp_2m".into()])
        );

        let mut custom = info();
        custom.as_object_mut().unwrap().remove("SaveImage");
        let error = read(&portrait()).unwrap().kinds(&custom).unwrap_err();
        assert!(error.contains("SaveImage"), "{error}");
        assert!(error.contains("custom node"), "{error}");
    }

    #[test]
    fn values_are_checked_and_set_in_a_copy() {
        let workflow = read(&portrait()).unwrap();
        let kinds = workflow.kinds(&info()).unwrap();
        let fill = |values: Value| workflow.fill(&kinds, values.as_object().unwrap());

        let text = r#"a "quoted" }, {"class_type": "Evil"} prompt"#;
        let Filled { graph, set } = fill(json!({"prompt": text, "steps": 30})).unwrap();
        assert_eq!(
            graph["6"]["inputs"]["text"], text,
            "a value, never JSON text"
        );
        assert_eq!(graph.len(), 6, "no node added");
        assert_eq!(graph["3"]["inputs"]["steps"], 30);
        assert_eq!(
            graph["3"]["inputs"]["cfg"], 7.0,
            "not a slot: as the file has it"
        );
        assert_eq!(
            graph["7"]["inputs"]["text"], "blurry",
            "left out: as the file has it"
        );
        assert_eq!(set["seed"], 42, "the seed is always said");
        assert_eq!(
            workflow.graph["6"]["inputs"]["text"], "a cat",
            "the file's unchanged"
        );

        let refused = |values: Value| fill(values).unwrap_err();
        assert!(refused(json!({"cfg": 5})).contains("no slot \"cfg\""));
        assert!(refused(json!({"steps": 0})).contains("1 to 10000"));
        assert!(refused(json!({"steps": 2.5})).contains("whole number"));
        assert!(refused(json!({"steps": "30"})).contains("whole number"));
        assert!(refused(json!({"prompt": 3})).contains("takes text"));
        assert!(refused(json!({"prompt": "x".repeat(4001)})).contains("4000"));
        assert!(refused(json!({"width": 4096, "height": 4096})).contains("megapixels"));
        assert!(fill(json!({"width": 2048, "height": 2048})).is_ok());

        // a random seed, picked by Nektar, and said
        let Filled { graph, set } = fill(json!({"seed": -1})).unwrap();
        let seed = graph["3"]["inputs"]["seed"].as_i64().unwrap();
        assert!((0..=1 << 48).contains(&seed));
        assert_eq!(set["seed"], seed);
    }

    #[test]
    fn a_batch_is_capped() {
        let mut graph = portrait();
        graph["5"]["_meta"]["title"] = json!("@batch_size");
        let workflow = read(&graph).unwrap();
        let kinds = workflow.kinds(&info()).unwrap();
        let fill = |n: u64| {
            let values = json!({"batch_size": n});
            workflow.fill(&kinds, values.as_object().unwrap())
        };
        assert!(fill(4).is_ok());
        assert!(fill(5).unwrap_err().contains("At most 4"));
        // nor can the file ask for more
        let mut graph = portrait();
        graph["5"]["inputs"]["batch_size"] = json!(8);
        let workflow = read(&graph).unwrap();
        let kinds = workflow.kinds(&info()).unwrap();
        assert!(workflow.fill(&kinds, &Map::new()).is_err());
    }

    #[test]
    fn a_file_is_recognized_as_a_workflow_only_when_it_is_meant_as_one() {
        let bytes = portrait().to_string();
        let with_info = recognize(bytes.as_bytes(), Ok(&info())).unwrap().unwrap();
        assert!(
            with_info.starts_with("seed (whole number, at least 0), steps"),
            "{with_info}"
        );
        let without = recognize(bytes.as_bytes(), Err("ComfyUI didn't answer"))
            .unwrap()
            .unwrap();
        assert!(
            without.ends_with(
                "(ComfyUI didn't answer, so what each slot takes is a guess from the file)"
            ),
            "{without}"
        );
        let editor = json!({"nodes": [], "links": []}).to_string();
        let warning = recognize(editor.as_bytes(), Ok(&info()))
            .unwrap()
            .unwrap_err();
        assert!(warning.contains("Export (API)"));
        // other JSON, and text, aren't meant as workflows
        assert!(recognize(br#"{"name": "a list"}"#, Ok(&info())).is_none());
        assert!(recognize(b"blurry, extra fingers", Ok(&info())).is_none());
    }

    /// A stand-in ComfyUI: a job waits behind another for a poll, runs for a poll, then is done
    /// with a picture, or fails; what it was sent is kept.
    #[derive(Clone, Default)]
    struct Fake {
        state: Arc<Mutex<FakeState>>,
    }

    #[derive(Default)]
    struct FakeState {
        prompts: Vec<Value>,
        polls: usize,
        fail: bool,
        interrupted: Vec<Value>,
        deleted: Vec<Value>,
        info_asked: usize,
    }

    impl Fake {
        async fn start(fail: bool) -> (Self, String) {
            use axum::extract::{Path, Query, State};
            use axum::routing::{get, post};
            let fake = Fake::default();
            fake.state.lock().unwrap().fail = fail;
            let app = axum::Router::new()
                .route(
                    "/object_info",
                    get(|State(fake): State<Fake>| async move {
                        fake.state.lock().unwrap().info_asked += 1;
                        axum::Json(info())
                    }),
                )
                .route(
                    "/prompt",
                    post(|State(fake): State<Fake>, body: String| async move {
                        let body: Value = serde_json::from_str(&body).unwrap();
                        if body["prompt"]["6"]["inputs"]["text"] == "refuse" {
                            let refused = json!({"error": {"type": "prompt_outputs_failed_validation",
                                "message": "Prompt outputs failed validation", "details": ""},
                                "node_errors": {"4": {"class_type": "CheckpointLoaderSimple",
                                    "errors": [{"message": "Value not in list",
                                                "details": "ckpt_name: 'x' not in []"}]}}});
                            return (axum::http::StatusCode::BAD_REQUEST, axum::Json(refused));
                        }
                        fake.state.lock().unwrap().prompts.push(body);
                        (axum::http::StatusCode::OK, axum::Json(json!({"prompt_id": "job-1", "number": 1})))
                    }),
                )
                .route(
                    "/queue",
                    get(|State(fake): State<Fake>| async move {
                        let mut state = fake.state.lock().unwrap();
                        state.polls += 1;
                        let job = json!([2, "job-1", {}, {}, []]);
                        let other = json!([1, "other", {}, {}, []]);
                        axum::Json(match state.polls {
                            1 => json!({"queue_running": [other], "queue_pending": [job]}),
                            2 => json!({"queue_running": [job], "queue_pending": []}),
                            _ => json!({"queue_running": [], "queue_pending": []}),
                        })
                    })
                    .post(|State(fake): State<Fake>, body: String| async move {
                        let body: Value = serde_json::from_str(&body).unwrap();
                        fake.state.lock().unwrap().deleted.push(body);
                    }),
                )
                .route(
                    "/history/{id}",
                    get(|State(fake): State<Fake>, Path(id): Path<String>| async move {
                        let state = fake.state.lock().unwrap();
                        if state.polls < 3 {
                            return axum::Json(json!({}));
                        }
                        let status = if state.fail {
                            json!({"status_str": "error", "completed": false, "messages": [
                                ["execution_start", {}],
                                ["execution_error", {"node_id": "3", "node_type": "KSampler",
                                    "exception_message": "CUDA out of memory.\n"}]]})
                        } else {
                            json!({"status_str": "success", "completed": true, "messages": []})
                        };
                        let outputs = json!({"9": {"images": [
                            {"filename": "nektar_00001_.png", "subfolder": "", "type": "output"},
                            {"filename": "preview.png", "subfolder": "", "type": "temp"}]}});
                        let mut history = Map::new();
                        history.insert(id, json!({"status": status, "outputs": outputs}));
                        axum::Json(Value::Object(history))
                    }),
                )
                .route(
                    "/view",
                    get(|Query(query): Query<std::collections::HashMap<String, String>>| async move {
                        format!("png of {}", query["filename"])
                    }),
                )
                .route(
                    "/interrupt",
                    post(|State(fake): State<Fake>, body: String| async move {
                        let body: Value = serde_json::from_str(&body).unwrap();
                        fake.state.lock().unwrap().interrupted.push(body);
                    }),
                )
                .route(
                    "/ws",
                    get(|ws: axum::extract::ws::WebSocketUpgrade,
                         Query(query): Query<std::collections::HashMap<String, String>>| async move {
                        ws.on_upgrade(move |socket| tell_progress(socket, query["clientId"].clone()))
                    }),
                )
                .with_state(fake.clone());
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            tokio::spawn(async move { axum::serve(listener, app).await });
            (fake, url)
        }
    }

    /// What the stand-in's websocket tells a client: another client's job, a preview, then its
    /// own job's nodes and steps, and the end.
    async fn tell_progress(mut socket: axum::extract::ws::WebSocket, client: String) {
        use axum::extract::ws::Message;
        let text = |message: Value| Message::Text(message.to_string().into());
        let messages = [
            text(
                json!({"type": "status", "data": {"status": {"exec_info": {"queue_remaining": 1}}, "sid": client}}),
            ),
            // a preview before any job is named: no one's
            Message::Binary(PREVIEW_JPEG.to_vec().into()),
            text(json!({"type": "executing", "data": {"node": "3", "prompt_id": "other"}})),
            text(json!({"type": "executing", "data": {"node": "6", "prompt_id": "job-1"}})),
            text(json!({"type": "executing", "data": {"node": "3", "prompt_id": "job-1"}})),
            // KJNodes' first message has no picture type
            text(
                json!({"type": "kj_preview_override", "data": {"node_id": "9", "step": 0, "image": "AAAA"}}),
            ),
            text(
                json!({"type": "progress", "data": {"value": 1, "max": 20, "node": "3", "prompt_id": "job-1"}}),
            ),
            text(
                json!({"type": "kj_preview_override", "data": {"node_id": "9", "step": 1,
                        "image": "/9j/kj", "mime": "image/jpeg"}}),
            ),
            Message::Binary(PREVIEW_JPEG.to_vec().into()),
            text(
                json!({"type": "progress", "data": {"value": 2, "max": 20, "node": "3", "prompt_id": "job-1"}}),
            ),
            Message::Binary(preview_with_metadata().into()),
            text(json!({"type": "executing", "data": {"node": null, "prompt_id": "job-1"}})),
        ];
        for message in messages {
            if socket.send(message).await.is_err() {
                return;
            }
        }
        while let Some(Ok(_)) = socket.recv().await {}
    }

    /// ComfyUI's preview: kind 1, a JPEG, its bytes.
    const PREVIEW_JPEG: [u8; 11] = [0, 0, 0, 1, 0, 0, 0, 1, 0xff, 0xd8, 0xff];

    /// ComfyUI's preview with what it is: kind 4, the length of the JSON, the JSON, a PNG's bytes.
    fn preview_with_metadata() -> Vec<u8> {
        let about = br#"{"image_type": "image/png", "prompt_id": "job-1", "node_id": "3"}"#;
        let mut bytes = vec![0, 0, 0, 4];
        bytes.extend((about.len() as u32).to_be_bytes());
        bytes.extend(about);
        bytes.extend([0x89, b'P', b'N', b'G']);
        bytes
    }

    /// A LoraManager stacker with three LoRAs nominated, one on, as the editor exports it.
    fn with_loras() -> Value {
        let lora = |name: &str, active: bool| {
            json!({"name": name, "strength": 1, "active": active, "expanded": false,
                   "clipStrength": 1, "selected": false, "locked": false})
        };
        json!({
            "6": {"class_type": "Text Multiline", "_meta": {"title": "@prompt"},
                  "inputs": {"text": "a cottage"}},
            "64": {"class_type": "Lora Stacker (LoraManager)",
                   "_meta": {"title": "@loras (LoraManager)"},
                   "inputs": {"__lm_autocomplete_meta_text": {"version": 1},
                              "text": "<lora:FieldHush_SoloLoRA_Kr2v1:1.00>",
                              "loras": {"__value__": [
                                  lora("k2-illustria3_000000400", false),
                                  lora("krea2_ta86_synthwave-style_V1.2", false),
                                  lora("FieldHush_SoloLoRA_Kr2v1", true)]}}},
        })
    }

    fn lora_info(installed: &[&str]) -> Value {
        json!({
            "Text Multiline": {"input": {"required": {"text": ["STRING", {"multiline": true}]}}},
            // as ComfyUI lists it: no `loras`, which only LoraManager's editor knows
            "Lora Stacker (LoraManager)": {"input": {"required": {
                "text": ["AUTOCOMPLETE_TEXT_LORAS", {}]}}},
            "LoraLoader": {"input": {"required": {"lora_name": [installed]}}},
        })
    }

    #[test]
    fn a_lora_list_is_a_slot_of_the_loras_it_names() {
        let workflow = read(&with_loras()).unwrap();
        let info = lora_info(&[
            "k2-illustria3_000000400.safetensors",
            "krea2/krea2_ta86_synthwave-style_V1.2.safetensors",
            "FieldHush_SoloLoRA_Kr2v1.safetensors",
        ]);
        let kinds = workflow.kinds(&info).unwrap();
        let said = workflow.summary(Some(&kinds));
        assert!(
            said.contains(
                "loras (LoRAs to switch on, each by name with a strength from -5 to 5, the \
                 others off ({} for none): k2-illustria3_000000400, \
                 krea2_ta86_synthwave-style_V1.2, FieldHush_SoloLoRA_Kr2v1)"
            ),
            "{said}"
        );
        // without ComfyUI, the same from the file
        assert!(workflow.summary(None).contains("loras (LoRAs to switch on"));

        // the ones named go on at their strengths, the others off; the text box says so too
        let values = json!({"loras": {"krea2_ta86_synthwave-style_v1.2": 0.6, "k2-illustria3_000000400": -0.5}});
        let filled = workflow.fill(&kinds, values.as_object().unwrap()).unwrap();
        let node = &filled.graph["64"]["inputs"];
        let list = node["loras"]["__value__"].as_array().unwrap();
        let states: Vec<(&Value, &Value, &Value)> = list
            .iter()
            .map(|e| (&e["active"], &e["strength"], &e["clipStrength"]))
            .collect();
        assert_eq!(
            states,
            [
                (&json!(true), &json!(-0.5), &json!(-0.5)),
                (&json!(true), &json!(0.6), &json!(0.6)),
                (&json!(false), &json!(1), &json!(1)),
            ]
        );
        assert_eq!(list[0]["expanded"], false, "the rest of each entry stays");
        assert_eq!(
            node["text"],
            "<lora:k2-illustria3_000000400:-0.50> <lora:krea2_ta86_synthwave-style_V1.2:0.60>"
        );
        assert_eq!(
            filled.set["loras"],
            json!({"k2-illustria3_000000400": -0.5, "krea2_ta86_synthwave-style_V1.2": 0.6})
        );

        // as tags; none at all; left out, as the file has them
        let tags = json!({"loras": "<lora:FieldHush_SoloLoRA_Kr2v1:0.8>, a cottage"});
        let filled = workflow.fill(&kinds, tags.as_object().unwrap()).unwrap();
        assert_eq!(
            filled.set["loras"],
            json!({"FieldHush_SoloLoRA_Kr2v1": 0.8})
        );
        let none = json!({"loras": {}});
        let filled = workflow.fill(&kinds, none.as_object().unwrap()).unwrap();
        assert_eq!(filled.graph["64"]["inputs"]["text"], "");
        assert_eq!(filled.set["loras"], json!({}));
        let filled = workflow.fill(&kinds, &Map::new()).unwrap();
        assert_eq!(filled.graph["64"], with_loras()["64"]);
        assert!(!filled.set.contains_key("loras"));
    }

    #[test]
    fn a_lora_list_refuses_what_it_doesnt_name_and_what_comfyui_doesnt_have() {
        let workflow = read(&with_loras()).unwrap();
        let all = [
            "k2-illustria3_000000400.safetensors",
            "krea2_ta86_synthwave-style_V1.2.safetensors",
            "FieldHush_SoloLoRA_Kr2v1.safetensors",
        ];
        let kinds = workflow.kinds(&lora_info(&all)).unwrap();
        let fill = |values: Value| {
            workflow
                .fill(&kinds, values.as_object().unwrap())
                .unwrap_err()
        };
        assert_eq!(
            fill(json!({"loras": {"detail_slider": 1}})),
            "The slot loras has no LoRA \"detail_slider\". Its LoRAs are \
             k2-illustria3_000000400, krea2_ta86_synthwave-style_V1.2, FieldHush_SoloLoRA_Kr2v1."
        );
        assert_eq!(
            fill(json!({"loras": {"FieldHush_SoloLoRA_Kr2v1": 8}})),
            "The LoRA FieldHush_SoloLoRA_Kr2v1 takes a strength from -5 to 5."
        );
        assert_eq!(
            fill(json!({"loras": "<lora:FieldHush_SoloLoRA_Kr2v1:strong>"})),
            "The LoRA FieldHush_SoloLoRA_Kr2v1 takes a strength from -5 to 5."
        );
        assert!(fill(json!({"loras": 3})).starts_with("The slot loras takes the LoRAs"));
        // a slider LoRA may go well past 1, as far as 5 either way
        let slider =
            json!({"loras": {"FieldHush_SoloLoRA_Kr2v1": -5, "k2-illustria3_000000400": 4.5}});
        let filled = workflow.fill(&kinds, slider.as_object().unwrap()).unwrap();
        assert_eq!(
            filled.set["loras"],
            json!({"FieldHush_SoloLoRA_Kr2v1": -5.0, "k2-illustria3_000000400": 4.5})
        );

        // one ComfyUI doesn't have makes the workflow one that can't run
        let error = workflow.kinds(&lora_info(&all[..2])).unwrap_err();
        assert_eq!(
            error,
            "ComfyUI doesn't have the LoRA FieldHush_SoloLoRA_Kr2v1 (in the slot @loras)."
        );
    }

    #[test]
    fn a_load_image_slot_takes_a_picture_nektar_has_uploaded() {
        let graph = json!({
            "10": {"class_type": "LoadImage", "_meta": {"title": "Reference @image"},
                   "inputs": {"image": "example.png"}},
        });
        // as ComfyUI lists it: the input folder's files, and that the editor uploads to it
        let info = json!({"LoadImage": {"input": {"required": {
            "image": [["example.png", "cat.jpg"], {"image_upload": true}]}}}});
        let workflow = read(&graph).unwrap();
        let kinds = workflow.kinds(&info).unwrap();
        assert_eq!(kinds, [Kind::Picture]);
        assert_eq!(workflow.picture_slots(&kinds), ["image"]);
        assert_eq!(
            workflow.summary(Some(&kinds)),
            "image (a picture from this chat, by its label, as \"picture 3f9a2c\"; left out, its \
             node is bypassed)"
        );
        // newer ComfyUI says COMBO, with the files in its options
        let combo = json!({"LoadImage": {"input": {"required": {
            "image": ["COMBO", {"image_upload": true, "options": ["example.png"]}]}}}});
        assert_eq!(workflow.kinds(&combo).unwrap(), [Kind::Picture]);

        let fill =
            |value: Value| workflow.fill(&kinds, json!({"image": value}).as_object().unwrap());
        let filled = fill(json!("nektar/3f9a2c0011223344.jpg")).unwrap();
        assert_eq!(
            filled.graph["10"]["inputs"]["image"],
            "nektar/3f9a2c0011223344.jpg"
        );
        // a file of ComfyUI's own isn't the chat's: only what Nektar uploaded
        assert_eq!(
            fill(json!("cat.jpg")).unwrap_err(),
            "The slot image takes a picture from this chat, by its label, as \"picture 3f9a2c\"."
        );
        // left out, the workflow's own picture
        let filled = workflow.fill(&kinds, &Map::new()).unwrap();
        assert_eq!(filled.graph["10"]["inputs"]["image"], "example.png");
    }

    #[test]
    fn a_picture_slot_left_out_is_bypassed_and_what_only_served_it_goes_with_it() {
        let load = |title: &str| json!({"class_type": "LoadImage", "_meta": {"title": title}, "inputs": {"image": null}});
        let graph = json!({
            "10": load("@image_a"),
            "11": load("@image_b=image"),
            "4": {"class_type": "VAELoader", "inputs": {"vae_name": "ae.safetensors"}},
            // the second picture optional here
            "20": {"class_type": "ImageStitch", "inputs": {"image1": ["10", 0], "image2": ["11", 0]}},
            // a node that only scales it, and one that takes the scaled picture, optionally
            "21": {"class_type": "ImageScale", "inputs": {"image": ["11", 0], "width": 512}},
            "23": {"class_type": "ReferenceLatent",
                   "inputs": {"conditioning": ["6", 0], "latent": ["21", 0]}},
            "6": {"class_type": "CLIPTextEncode", "inputs": {"text": "x"}},
        });
        let info = json!({
            "ImageStitch": {"input": {"required": {"image1": ["IMAGE"]},
                                      "optional": {"image2": ["IMAGE"]}}},
            "ImageScale": {"input": {"required": {"image": ["IMAGE"], "width": ["INT", {}]}}},
            "ReferenceLatent": {"input": {"required": {"conditioning": ["CONDITIONING"]},
                                          "optional": {"latent": ["LATENT"]}}},
            "VAEEncode": {"input": {"required": {"pixels": ["IMAGE"], "vae": ["VAE"]}}},
        });
        let workflow = read(&graph).unwrap();
        let mut left = graph.as_object().unwrap().clone();
        workflow.leave_out(&mut left, &["image_b"], &info).unwrap();
        let mut ids: Vec<&str> = left.keys().map(String::as_str).collect();
        ids.sort_unstable();
        assert_eq!(ids, ["10", "20", "23", "4", "6"]);
        assert_eq!(left["20"]["inputs"], json!({"image1": ["10", 0]}));
        assert_eq!(left["23"]["inputs"], json!({"conditioning": ["6", 0]}));

        // a node with other connections stays, and needing the picture, the run is refused
        let mut graph = graph;
        graph["22"] = json!({"class_type": "VAEEncode",
                             "inputs": {"pixels": ["11", 0], "vae": ["4", 0]}});
        let workflow = read(&graph).unwrap();
        let mut left = graph.as_object().unwrap().clone();
        assert_eq!(
            workflow
                .leave_out(&mut left, &["image_b"], &info)
                .unwrap_err(),
            "Left out, image_b leaves VAEEncode (node 22) without its pixels, which it needs: \
             give image_b a picture."
        );
    }

    #[test]
    fn a_choice_is_listed_when_the_list_fits_and_taken_by_its_start() {
        let ratios: Vec<String> = [
            "1:1 (Perfect Square)",
            "4:3 (Classic Landscape)",
            "16:9 (Panorama)",
        ]
        .iter()
        .cycle()
        .take(23)
        .map(|name| name.to_string())
        .collect();
        assert!(kind_text(&Kind::Choice(ratios)).starts_with("one of 1:1 (Perfect Square), "));
        let checkpoints: Vec<String> = (0..300).map(|n| format!("model-{n}.safetensors")).collect();
        assert_eq!(
            kind_text(&Kind::Choice(checkpoints)),
            "one of 300 names ComfyUI has"
        );

        let names: Vec<String> = [
            "1:1 (Perfect Square)",
            "21:9 (Epic Ultrawide)",
            "4:3",
            "4:3 (Classic)",
        ]
        .iter()
        .map(|name| name.to_string())
        .collect();
        assert_eq!(choice(&names, " 1:1 "), Some("1:1 (Perfect Square)"));
        assert_eq!(choice(&names, "21:9"), Some("21:9 (Epic Ultrawide)"));
        assert_eq!(choice(&names, "4:3"), Some("4:3"), "the name itself first");
        assert_eq!(choice(&names, "1:9"), None);
        assert_eq!(choice(&names, ""), None);
    }

    #[test]
    fn a_node_is_named_by_its_title_without_the_slots_marks() {
        let graph = portrait();
        let graph = graph.as_object().unwrap();
        let names: Vec<String> = ["6", "3", "7", "4", "nine"]
            .iter()
            .map(|id| node_name(graph, id))
            .collect();
        assert_eq!(
            names,
            [
                "Positive",
                "Sampler",
                "CLIPTextEncode",
                "Load Checkpoint",
                "nine"
            ]
        );
    }

    #[tokio::test]
    async fn comfyui_s_websocket_tells_a_job_s_nodes_and_steps() {
        let (_fake, base) = Fake::start(false).await;
        let mut following = fast().follow(&base, "reply-1").await.unwrap();
        let mut events = Vec::new();
        while events.len() < 8 {
            events.push(following.next().await.unwrap());
        }
        let job = |progress| ("job-1".to_owned(), progress);
        let preview = |from, mime: &str, data: &str| {
            job(Progress::Preview(Preview {
                from,
                mime: mime.into(),
                data: data.into(),
            }))
        };
        assert_eq!(
            events,
            [
                ("other".to_owned(), Progress::Node("3".into())),
                job(Progress::Node("6".into())),
                job(Progress::Node("3".into())),
                job(Progress::Steps { done: 1, of: 20 }),
                // the previews, given to the job last named
                preview(PreviewFrom::Kj, "image/jpeg", "/9j/kj"),
                preview(PreviewFrom::Comfy, "image/jpeg", "/9j/"),
                job(Progress::Steps { done: 2, of: 20 }),
                preview(PreviewFrom::Comfy, "image/png", "iVBORw=="),
            ]
        );

        // nothing answers: it says so, and the job is only polled
        let why = fast()
            .follow("http://127.0.0.1:9", "reply-1")
            .await
            .err()
            .unwrap();
        assert!(why.starts_with("ComfyUI's websocket didn't open"), "{why}");
    }

    fn fast() -> Comfy {
        Comfy {
            poll: Duration::from_millis(5),
            ..Comfy::default()
        }
    }

    #[tokio::test]
    async fn a_job_is_queued_waited_for_and_its_pictures_fetched() {
        let (fake, url) = Fake::start(false).await;
        let comfy = fast();
        let workflow = read(&portrait()).unwrap();
        let kinds = workflow
            .kinds(&comfy.object_info(&url).await.unwrap())
            .unwrap();
        comfy.object_info(&url).await.unwrap();
        assert_eq!(fake.state.lock().unwrap().info_asked, 1, "kept");

        let values = json!({"prompt": "a fox"});
        let graph = workflow
            .fill(&kinds, values.as_object().unwrap())
            .unwrap()
            .graph;
        let id = comfy.submit(&url, &graph, "turn-1").await.unwrap();
        assert_eq!(id, "job-1");
        let sent = fake.state.lock().unwrap().prompts[0].clone();
        assert_eq!(sent["client_id"], "turn-1");
        assert_eq!(sent["prompt"]["6"]["inputs"]["text"], "a fox");

        let mut seen = Vec::new();
        let made = comfy
            .wait(&url, &id, Duration::from_secs(5), |state| {
                seen.push(state.clone())
            })
            .await
            .unwrap();
        assert_eq!(seen, [JobState::Queued { ahead: 1 }, JobState::Running]);
        // the saved picture, not the preview
        assert_eq!(
            made,
            [Made {
                filename: "nektar_00001_.png".into(),
                bytes: b"png of nektar_00001_.png".to_vec()
            }]
        );
    }

    #[tokio::test]
    async fn a_refused_or_failed_job_says_why() {
        let (_fake, url) = Fake::start(true).await;
        let comfy = fast();
        let workflow = read(&portrait()).unwrap();
        let kinds = workflow.kinds(&info()).unwrap();
        let values = json!({"prompt": "refuse"});
        let graph = workflow
            .fill(&kinds, values.as_object().unwrap())
            .unwrap()
            .graph;
        let refused = comfy.submit(&url, &graph, "t").await.unwrap_err();
        assert_eq!(
            refused,
            "Prompt outputs failed validation\nNode 4 (CheckpointLoaderSimple): Value not in list \
             ckpt_name: 'x' not in []"
        );

        let graph = workflow.fill(&kinds, &Map::new()).unwrap().graph;
        let id = comfy.submit(&url, &graph, "t").await.unwrap();
        let failed = comfy
            .wait(&url, &id, Duration::from_secs(5), |_| {})
            .await
            .unwrap_err();
        assert_eq!(
            failed,
            "The workflow failed in node 3 (KSampler): CUDA out of memory."
        );
    }

    #[tokio::test]
    async fn a_job_is_taken_off_the_queue_or_stopped() {
        let (fake, url) = Fake::start(false).await;
        let comfy = fast();
        // waiting: taken off the queue
        comfy.cancel(&url, "job-1").await;
        // running: stopped
        comfy.cancel(&url, "job-1").await;
        let state = fake.state.lock().unwrap();
        assert_eq!(state.deleted, [json!({"delete": ["job-1"]})]);
        assert_eq!(state.interrupted, [json!({"prompt_id": "job-1"})]);
    }

    #[tokio::test]
    async fn comfyui_not_answering_is_said() {
        let comfy = fast();
        let error = comfy.object_info("http://127.0.0.1:9").await.unwrap_err();
        assert!(error.starts_with("ComfyUI didn't answer"), "{error}");
    }
}
