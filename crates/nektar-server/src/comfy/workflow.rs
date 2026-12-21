//! A workflow as its file has it, and the slots the model may fill.
//!
//! A workflow is ComfyUI's API export (Workflow → Export (API)): an object of nodes, each with
//! its `class_type`, its `inputs` and `_meta.title`. A slot is marked in a node's title:
//!
//! - `@prompt` on a node with one input that takes a value (CLIPTextEncode's `text`) makes that
//!   input the slot `prompt`; on a node with an input of that name, it is that input;
//! - `@negative=text` makes the input `text` the slot `negative`;
//! - other words in the title stay as they are: "Positive @prompt" is fine;
//! - one name on two nodes is one slot that sets both, when the two take the same type;
//! - `@*` makes each of the node's inputs that takes a value a slot of the input's name, but
//!   those its other marks name: `@* @haze=haze_strength`. A name `@*` gives that another node
//!   also has is refused rather than joined: one of the two is named with `@name=input`;
//! - `@output` isn't a slot: it marks the node whose pictures are the result, when the workflow
//!   only previews them (see `Comfy::wait`).
//!
//! An input linked to another node's output (`["4", 0]`) can't be a slot. What a slot takes
//! comes from ComfyUI (`GET /object_info`): a whole number or a number with its limits, text,
//! yes or no, or one of a list of names. Nektar's own caps go on top (`check_caps`).

use serde_json::{Map, Value, json};

use super::lora::{
    Loras, MAX_LORA_STRENGTH, Others, active_loras, check_installed, closest, lora_entries,
    lora_key, lora_names, lora_stem, lora_tags, switch_loras, takes_loras,
};

/// Most pictures one run may make, in a slot named `batch_size`.
const MAX_BATCH: u64 = 4;

/// Most pixels a picture may have, width × height, on a node that has both.
const MAX_PIXELS: u64 = 4 << 20;

/// Longest text a slot takes, in characters.
const MAX_TEXT: usize = 4000;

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
    /// the strength it gives, and no others; it may add others ComfyUI has
    Loras(Loras),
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
        let mut slots = Slots::default();
        for (id, node) in &graph {
            let title = node["_meta"]["title"].as_str().unwrap_or_default();
            let marks: Vec<&str> = title
                .split_whitespace()
                .filter_map(|word| word.strip_prefix('@'))
                .collect();
            let mut named = Vec::new();
            for mark in marks.iter().filter(|mark| ![ALL, OUTPUT].contains(*mark)) {
                let (name, target) = target(id, node, mark)?;
                named.push(target.input.clone());
                let default = node["inputs"][&target.input].clone();
                slots.add(name, target, default, false)?;
            }
            if marks.contains(&ALL) {
                for (name, target, default) in every_input(id, node, &named)? {
                    slots.add(name, target, default, true)?;
                }
            }
        }
        let slots = slots.all;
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
                    return Ok(Kind::Loras(Loras {
                        list: slot.default.clone(),
                        others: Others::NotAsked,
                    }));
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

    /// The slots that take LoRAs, by name.
    pub fn lora_slots<'a>(&'a self, kinds: &[Kind]) -> Vec<&'a str> {
        self.slots
            .iter()
            .zip(kinds)
            .filter(|(_, kind)| matches!(kind, Kind::Loras(_)))
            .map(|(slot, _)| slot.name.as_str())
            .collect()
    }

    /// The LoRAs the lists of the slots of LoRAs name; none when it has no such slot.
    pub fn nominated_loras(&self, kinds: &[Kind]) -> Option<Vec<String>> {
        let lists: Vec<&Loras> = kinds
            .iter()
            .filter_map(|kind| match kind {
                Kind::Loras(loras) => Some(loras),
                _ => None,
            })
            .collect();
        (!lists.is_empty()).then(|| {
            lists
                .iter()
                .flat_map(|loras| lora_names(&loras.list))
                .collect()
        })
    }

    /// Whether each slot of LoRAs `values` gives takes every LoRA it names. One it doesn't may
    /// be newer than what's kept of ComfyUI's lists.
    pub fn takes_loras(&self, kinds: &[Kind], values: &Map<String, Value>) -> bool {
        self.slots
            .iter()
            .zip(kinds)
            .all(|(slot, kind)| match (kind, values.get(&slot.name)) {
                (Kind::Loras(loras), Some(value)) => takes_loras(loras, value),
                _ => true,
            })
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
                        lora if lora_entries(lora).is_some() => kind_text(&Kind::Loras(Loras {
                            list: lora.clone(),
                            others: Others::NotAsked,
                        })),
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
    if name == OUTPUT {
        return Err(format!(
            "@{mark} on node {id} ({class}): @output marks the node whose pictures are the \
             result, and takes no input. Give the slot another name."
        ));
    }
    if !is_slot_name(name) {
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

/// The mark that makes each of a node's inputs that takes a value a slot of its name.
const ALL: &str = "*";

/// The mark on a node whose pictures are the result, among several that preview theirs.
const OUTPUT: &str = "output";

/// Whether `node`'s title marks it `@output`.
pub(super) fn marks_output(node: &Value) -> bool {
    node["_meta"]["title"]
        .as_str()
        .unwrap_or_default()
        .split_whitespace()
        .any(|word| word.strip_prefix('@') == Some(OUTPUT))
}

/// The slots read so far, and the names `@*` gave.
#[derive(Default)]
struct Slots {
    all: Vec<Slot>,
    given_by_all: Vec<String>,
}

impl Slots {
    /// Slot `name` sets `target` too, or is a new one. One name on two nodes is one slot, unless
    /// `@*` gave it on one of them (`by_all`): a name a node happens to have isn't joined to
    /// another's without the workflow saying so.
    fn add(
        &mut self,
        name: String,
        target: Target,
        default: Value,
        by_all: bool,
    ) -> Result<(), String> {
        let Some(slot) = self.all.iter_mut().find(|s| s.name == name) else {
            if by_all {
                self.given_by_all.push(name.clone());
            }
            self.all.push(Slot {
                name,
                targets: vec![target],
                default,
            });
            return Ok(());
        };
        if by_all || self.given_by_all.contains(&name) {
            return Err(format!(
                "The slot @{name} is on {} and on {}, by @* on one of them: name one with \
                 @other_name={}.",
                describe_target(&slot.targets[0]),
                describe_target(&target),
                target.input
            ));
        }
        if json_type(&slot.default) != json_type(&default) {
            return Err(format!(
                "The slot @{name} is on two inputs that take different things ({} and {}).",
                describe_target(&slot.targets[0]),
                describe_target(&target)
            ));
        }
        slot.targets.push(target);
        Ok(())
    }
}

/// The slots `@*` makes of node `id`: each of its inputs that takes a value, by its own name,
/// but those its other marks name (`named`).
fn every_input(
    id: &str,
    node: &Value,
    named: &[String],
) -> Result<Vec<(String, Target, Value)>, String> {
    let class = node["class_type"].as_str().unwrap_or_default();
    let inputs = node["inputs"].as_object().expect("checked");
    inputs
        .iter()
        .filter(|(input, value)| !is_link(value) && !named.contains(input))
        .map(|(input, value)| {
            if !is_slot_name(input) {
                return Err(format!(
                    "@* on node {id} ({class}) can't make a slot of the input {input}: a slot's \
                     name is lowercase letters, digits and _, starting with a letter. Name it \
                     with @name={input}."
                ));
            }
            let target = Target {
                node: id.to_owned(),
                class: class.to_owned(),
                input: input.clone(),
            };
            Ok((input.clone(), target, value.clone()))
        })
        .collect()
}

/// A slot's name: lowercase letters, digits and _, starting with a letter.
fn is_slot_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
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
pub(super) fn input_spec<'a>(info: &'a Value, class: &str, input: &str) -> Option<&'a Value> {
    let inputs = &info[class]["input"];
    inputs["required"]
        .get(input)
        .or_else(|| inputs["optional"].get(input))
}

/// What an input takes, from its spec; none for one that takes another node's output.
pub(super) fn kind_of(spec: &Value) -> Option<Kind> {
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

/// What a slot of `kind` takes, as the model and the skill editor are told.
pub fn kind_text(kind: &Kind) -> String {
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
        Kind::Loras(loras) => {
            let names = lora_names(&loras.list);
            let each = format!(
                "LoRAs to switch on, each by name with a strength from -{MAX_LORA_STRENGTH} to \
                 {MAX_LORA_STRENGTH}"
            );
            if names.is_empty() {
                format!("{each} ({{}} for none): those of its base model that find_loras finds")
            } else {
                format!(
                    "{each}, the others off ({{}} for none): its own {}, or others of its base \
                     model that find_loras finds",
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
        Kind::Choice(names) => {
            let Some(value) = value.as_str() else {
                return wrong(&kind_text(kind));
            };
            if let Some(choice) = choice(names, value) {
                return Ok(json!(choice));
            }
            let same = same_file(names, value);
            if same.len() > 1 {
                return Err(format!(
                    "The slot {name}: \"{}\" is the name of {} files: {}. Give the one meant \
                     as it is written here.",
                    value.trim(),
                    same.len(),
                    same.join(", ")
                ));
            }
            refused_choice(name, names, value)
        }
        Kind::Loras(loras) => switch_loras(name, loras, value),
        // the label is made the picture's name in ComfyUI before it is checked (turns/run.rs)
        Kind::Picture => match value.as_str() {
            Some(uploaded) if uploaded.starts_with(&format!("{UPLOAD_FOLDER}/")) => {
                Ok(json!(uploaded))
            }
            _ => wrong("a picture from this chat, by its label, as \"picture 3f9a2c\""),
        },
    }
}

/// The name a value means: the name itself, the one name it begins, as "4:3" is
/// "4:3 (Classic Landscape)", or the one file it names without its folder and extension, as
/// "jane_v1" is "characters/Jane_v1.safetensors".
fn choice<'a>(names: &'a [String], value: &str) -> Option<&'a str> {
    let value = value.trim();
    if let Some(name) = names.iter().find(|n| *n == value) {
        return Some(name);
    }
    let begun: Vec<&String> = names
        .iter()
        .filter(|n| !value.is_empty() && n.starts_with(&format!("{value} ")))
        .collect();
    if let [only] = begun.as_slice() {
        return Some(only);
    }
    match same_file(names, value).as_slice() {
        [only] => Some(only),
        _ => None,
    }
}

/// The files of a list of names that `value` names without their folder and extension, as
/// a list of LoRAs or checkpoints has them; case doesn't count.
fn same_file<'a>(names: &'a [String], value: &str) -> Vec<&'a str> {
    let key = lora_key(value.trim());
    if key.is_empty() {
        return Vec::new();
    }
    names
        .iter()
        .filter(|name| is_model_file(name) && lora_key(name) == key)
        .map(String::as_str)
        .collect()
}

/// Whether a name of a list is a model's file, as a LoRA's or a checkpoint's.
fn is_model_file(name: &str) -> bool {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    lora_stem(name).len() < base.len()
}

/// Why a list refuses `value`: the list, when it is short enough to give; else its closest
/// names, which a model can choose from without the whole list.
fn refused_choice(name: &str, names: &[String], value: &str) -> Result<Value, String> {
    let kind = Kind::Choice(names.to_vec());
    let takes = kind_text(&kind);
    if names.join(", ").len() <= MAX_CHOICES_TEXT {
        return Err(format!("The slot {name} takes {takes}."));
    }
    let near = closest(value, names, 5);
    if near.is_empty() {
        return Err(format!("The slot {name} takes {takes}."));
    }
    Err(format!(
        "The slot {name} takes {takes}. The closest to \"{}\" are {}.",
        value.trim(),
        near.join(", ")
    ))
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

/// The longest list of choices the model is given, in characters: a picture's aspect ratios fit,
/// every checkpoint there is doesn't.
const MAX_CHOICES_TEXT: usize = 1200;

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

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A text-to-picture workflow in API form, its slots marked.
    pub(crate) fn portrait() -> Value {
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
    pub(crate) fn info() -> Value {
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

    pub(crate) fn read(graph: &Value) -> Result<Workflow, String> {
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

    /// A post-processing workflow: a picture, a LUT with two slots, and an optics node with
    /// every input open (`@*`), one of them renamed.
    fn post_processing() -> Value {
        json!({
            "1": {"class_type": "LoadImage", "_meta": {"title": "@image"},
                  "inputs": {"image": "photo.png"}},
            "2": {"class_type": "ProPostApplyLUT", "_meta": {"title": "@lut_name @strength"},
                  "inputs": {"image": ["1", 0], "lut_name": "Portra 400.cube", "strength": 0.45,
                             "log": false}},
            "3": {"class_type": "OpticalRealism",
                  "_meta": {"title": "Optical Realism @* @haze=haze_strength"},
                  "inputs": {"image": ["2", 0], "depth_map": ["4", 0], "lens_distortion": -0.01,
                             "f_stop": "Manual", "haze_strength": 0.0,
                             "monochrome_grain": true}},
            "4": {"class_type": "DepthPro", "_meta": {"title": "Depth"},
                  "inputs": {"image": ["1", 0]}},
        })
    }

    #[test]
    fn every_input_of_a_node_marked_with_a_star_is_a_slot_but_those_wired_or_named() {
        let workflow = read(&post_processing()).unwrap();
        let names: Vec<&str> = workflow.slots.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "image",
                "lut_name",
                "strength",
                "haze",
                "lens_distortion",
                "f_stop",
                "monochrome_grain"
            ]
        );
        let haze = workflow.slot("haze").unwrap();
        assert_eq!(haze.targets[0].input, "haze_strength");
        let grain = workflow.slot("monochrome_grain").unwrap();
        assert_eq!(
            (grain.targets[0].node.as_str(), &grain.default),
            ("3", &json!(true))
        );
        assert_eq!(node_name(&workflow.graph, "3"), "Optical Realism");
    }

    #[test]
    fn a_name_a_star_gives_isn_t_joined_to_another_node_s() {
        let error = |graph: &Value| read(graph).unwrap_err();
        // the optics node has a strength too, which the LUT's slot already is
        let mut graph = post_processing();
        graph["3"]["inputs"]["strength"] = json!(0.3);
        let clash = error(&graph);
        assert!(
            clash.contains("@strength") && clash.contains("by @*"),
            "{clash}"
        );
        // either way round: a node after it naming one of the star's
        let mut graph = post_processing();
        graph["5"] = json!({"class_type": "Sharpen", "_meta": {"title": "@f_stop=radius"},
                            "inputs": {"image": ["3", 0], "radius": "Manual"}});
        assert!(error(&graph).contains("by @*"));
        // named otherwise, both are slots
        graph["5"]["_meta"]["title"] = json!("@sharpen_radius=radius");
        assert!(read(&graph).unwrap().slot("sharpen_radius").is_some());

        // an input whose name can't be a slot's is named in the title
        let mut graph = post_processing();
        graph["3"]["inputs"]["Gamma"] = json!(1.0);
        assert!(error(&graph).contains("Name it with @name=Gamma"));
        graph["3"]["_meta"]["title"] = json!("@* @haze=haze_strength @gamma=Gamma");
        assert_eq!(
            read(&graph).unwrap().slot("gamma").unwrap().targets[0].input,
            "Gamma"
        );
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
    fn a_file_of_a_list_is_taken_by_its_name_alone_and_a_long_list_names_the_closest() {
        let mut loras: Vec<String> = [
            "(none)",
            "Flux 2 9B/characters/jane_klein9b_v1.safetensors",
            "Flux 2 9B/characters/VG20Rebecca_SoloLoRA_F2K9v1.safetensors",
            "ZiT/characters/VG20Rebecca_SoloLoRA_Zv1.safetensors",
            "ZiT/characters/emily.safetensors",
            "Krea2/emily.safetensors",
        ]
        .iter()
        .map(|name| name.to_string())
        .collect();
        let kind = Kind::Choice(loras.clone());
        // by its name without folder and extension, any case, or with its extension
        for asked in [
            "jane_klein9b_v1",
            "JANE_KLEIN9B_V1",
            "jane_klein9b_v1.safetensors",
        ] {
            assert_eq!(
                check("lora_1", &kind, &json!(asked)),
                Ok(json!("Flux 2 9B/characters/jane_klein9b_v1.safetensors")),
                "{asked}"
            );
        }
        // the whole name as before, and "(none)", which isn't a file
        assert_eq!(
            check("lora_1", &kind, &json!("(none)")),
            Ok(json!("(none)"))
        );
        // a name two files have is refused with both
        assert_eq!(
            check("lora_1", &kind, &json!("emily")),
            Err("The slot lora_1: \"emily\" is the name of 2 files: \
                 ZiT/characters/emily.safetensors, Krea2/emily.safetensors. Give the one meant \
                 as it is written here."
                .to_owned())
        );
        // a name that isn't a file's isn't taken by the file's name: "none" isn't "(none)"
        assert_eq!(choice(&loras, "none"), None);

        // a list too long to give: the closest names instead
        loras.extend((0..60).map(|n| format!("styles/style-number-{n}.safetensors")));
        let kind = Kind::Choice(loras.clone());
        let Err(why) = check("lora_1", &kind, &json!("rebecca")) else {
            panic!("a name no file has is refused");
        };
        assert!(
            why.starts_with(&format!(
                "The slot lora_1 takes one of {} names ComfyUI has. The closest to \"rebecca\" \
                 are ",
                loras.len()
            )),
            "{why}"
        );
        assert!(why.contains("VG20Rebecca_SoloLoRA_F2K9v1"), "{why}");
        assert!(!why.contains("style-number"), "{why}");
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

    #[test]
    fn output_marks_the_result_and_is_no_slot() {
        let mut graph = portrait();
        graph["9"]["_meta"]["title"] = json!("Save @output");
        let workflow = read(&graph).unwrap();
        assert!(workflow.slot("output").is_none());
        assert!(marks_output(&graph["9"]));
        assert!(!marks_output(&graph["6"]));
        assert_eq!(node_name(&workflow.graph, "9"), "Save");

        graph["9"]["_meta"]["title"] = json!("Save @output=filename_prefix");
        let error = read(&graph).unwrap_err();
        assert!(error.contains("takes no input"), "{error}");
    }
}
