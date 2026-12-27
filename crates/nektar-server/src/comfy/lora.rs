//! A slot that is a list of LoRAs: LoraManager's stacker, whose list the workflow's author
//! filled. The model switches the ones it names on, each with a strength, and the others off.
//! It may also add another LoRA that ComfyUI has, of the workflow's base model ([`Others`]),
//! which it finds with the tool `find_loras` and LoraManager's list of what each LoRA is.

use serde_json::{Map, Value, json};

use super::workflow::{Kind, input_spec, kind_of};

/// The strongest a LoRA may be set, either way.
pub(super) const MAX_LORA_STRENGTH: f64 = 5.0;

/// What the model is told when a workflow's slot takes no LoRAs but its own, for want of a base
/// model.
pub const NO_BASE_MODEL: &str = "the workflow's base model isn't known: its file's description \
    has no line \"Base model: …\", and LoraManager doesn't know the base model of a LoRA the \
    workflow names. The user can add that line to the description";

/// What a slot of LoRAs takes: the LoRAs its list names, and others ComfyUI has.
#[derive(Debug, Clone, PartialEq)]
pub struct Loras {
    /// LoraManager's list, as the file has it
    pub list: Value,
    /// the other LoRAs it takes, once Nektar has asked which ([`allow_loras`])
    pub others: Others,
}

/// The LoRAs a workflow's slots take besides those their lists name.
#[derive(Debug, Clone, PartialEq)]
pub enum Others {
    /// not asked: only the list's own
    NotAsked,
    /// those of the workflow's base models, as LoraManager knows them; by name, as a stacker
    /// takes them
    OfBase {
        base_models: Vec<String>,
        names: Vec<String>,
    },
    /// any LoRA ComfyUI has: LoraManager didn't answer (`why`), so there's no base model to
    /// filter by
    Unfiltered { names: Vec<String>, why: String },
    /// none, as the workflow's base model isn't known ([`NO_BASE_MODEL`])
    NoBaseModel,
}

/// A LoRA as LoraManager knows it, from its list (`GET /api/lm/loras/list`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LoraInfo {
    /// the file's name without its folder and extension: the name a stacker takes
    pub name: String,
    /// its name on Civitai, or as the user gave it
    pub title: String,
    pub base_model: String,
    pub folder: String,
    pub trigger_words: Vec<String>,
    pub tags: Vec<String>,
    /// the user's notes on it
    pub notes: String,
    /// the strengths that suit it, as "strength 0.8"
    pub usage_tips: String,
    /// the user keeps it out of LoraManager's lists
    pub excluded: bool,
}

impl LoraInfo {
    /// An item of LoraManager's list; none without a file name.
    pub fn from_item(item: &Value) -> Option<LoraInfo> {
        let text = |value: &Value| value.as_str().unwrap_or_default().trim().to_owned();
        let texts = |value: &Value| -> Vec<String> {
            value
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(|t| t.trim().to_owned())
                .filter(|t| !t.is_empty())
                .collect()
        };
        // a JSON object in a string, "{}" when unset
        let tips: Value = serde_json::from_str(item["usage_tips"].as_str().unwrap_or("{}"))
            .unwrap_or(Value::Null);
        let usage_tips = tips
            .as_object()
            .into_iter()
            .flatten()
            .map(|(key, value)| {
                let value = value
                    .as_str()
                    .map_or_else(|| value.to_string(), str::to_owned);
                format!("{key} {value}")
            })
            .collect::<Vec<_>>()
            .join(", ");
        Some(LoraInfo {
            name: item["file_name"]
                .as_str()
                .filter(|n| !n.is_empty())?
                .to_owned(),
            title: text(&item["model_name"]),
            base_model: text(&item["base_model"]),
            folder: text(&item["folder"]),
            trigger_words: texts(&item["civitai"]["trainedWords"]),
            tags: texts(&item["tags"]),
            notes: text(&item["notes"]),
            usage_tips,
            excluded: item["exclude"] == true,
        })
    }

    /// Whether it is for one of `base_models`. One whose base model LoraManager doesn't know,
    /// or that the user keeps out, is for none.
    pub fn fits(&self, base_models: &[String]) -> bool {
        known_base_model(&self.base_model)
            && !self.excluded
            && base_models
                .iter()
                .any(|base| base.eq_ignore_ascii_case(&self.base_model))
    }
}

/// Whether LoraManager knows a base model: it says "Unknown", or nothing, when it doesn't.
fn known_base_model(base: &str) -> bool {
    !base.trim().is_empty() && !base.trim().eq_ignore_ascii_case("unknown")
}

/// The entries of a LoraManager LoRA list: `{"__value__": [...]}`, or the list itself, each with
/// a name.
pub(super) fn lora_entries(value: &Value) -> Option<&Vec<Value>> {
    let list = value.get("__value__").unwrap_or(value).as_array()?;
    list.iter()
        .all(|entry| entry["name"].is_string())
        .then_some(list)
}

pub(super) fn lora_names(list: &Value) -> Vec<String> {
    lora_entries(list)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry["name"].as_str().map(str::to_owned))
        .collect()
}

/// A LoRA's name as it can be compared: without its folder and extension, in lower case.
pub(super) fn lora_key(name: &str) -> String {
    lora_stem(name).to_lowercase()
}

/// A LoRA's name without its folder and extension, as a stacker names it.
pub(super) fn lora_stem(name: &str) -> &str {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    [".safetensors", ".ckpt", ".pt", ".bin"]
        .iter()
        .find_map(|ext| {
            base.len()
                .checked_sub(ext.len())
                .filter(|&at| base[at..].eq_ignore_ascii_case(ext))
                .map(|at| &base[..at])
        })
        .unwrap_or(base)
}

/// The LoRAs ComfyUI has, as its LoRA loader lists them, by the names a stacker takes; none
/// when it has no LoRA loader.
pub fn installed_loras(info: &Value) -> Option<Vec<String>> {
    match input_spec(info, "LoraLoader", "lora_name").and_then(kind_of) {
        Some(Kind::Choice(names)) => Some(
            names
                .iter()
                .map(|name| lora_stem(name).to_owned())
                .collect(),
        ),
        _ => None,
    }
}

/// That ComfyUI has each LoRA a list names, as its LoRA loader lists them (when it does).
pub(super) fn check_installed(info: &Value, slot: &str, list: &Value) -> Result<(), String> {
    let Some(installed) = installed_loras(info) else {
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

/// The base models a workflow's LoRAs are for: those its file's `description` names, each on a
/// line "Base model: Krea 2"; else those of the LoRAs its lists name (`nominated`), as
/// LoraManager's `library` knows them.
pub fn base_models(description: &str, nominated: &[String], library: &[LoraInfo]) -> Vec<String> {
    let mut bases: Vec<String> = description
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            let label = line.get(..11)?;
            label
                .eq_ignore_ascii_case("base model:")
                .then(|| line[11..].trim().to_owned())
        })
        .filter(|base| known_base_model(base))
        .collect();
    if bases.is_empty() {
        bases = library
            .iter()
            .filter(|lora| {
                known_base_model(&lora.base_model)
                    && nominated
                        .iter()
                        .any(|n| lora_key(n) == lora_key(&lora.name))
            })
            .map(|lora| lora.base_model.clone())
            .collect();
    }
    let mut seen: Vec<String> = Vec::new();
    bases.retain(|base| {
        let new = !seen.iter().any(|s| s.eq_ignore_ascii_case(base));
        seen.push(base.clone());
        new
    });
    bases
}

/// The LoRAs a workflow's slots take besides those their lists name: those ComfyUI has
/// (`installed`, when it says) of the workflow's base models, as LoraManager's `library` knows
/// them; every one it has when LoraManager didn't answer (`library` is why).
pub fn other_loras(
    installed: Option<&[String]>,
    library: Result<&[LoraInfo], &str>,
    description: &str,
    nominated: &[String],
) -> Others {
    let library = match library {
        Ok(library) => library,
        Err(why) => {
            return Others::Unfiltered {
                names: installed.unwrap_or_default().to_vec(),
                why: why.to_owned(),
            };
        }
    };
    let base_models = base_models(description, nominated, library);
    if base_models.is_empty() {
        return Others::NoBaseModel;
    }
    let has = |name: &str| {
        installed.is_none_or(|installed| installed.iter().any(|i| lora_key(i) == lora_key(name)))
    };
    let names = library
        .iter()
        .filter(|lora| lora.fits(&base_models) && has(&lora.name))
        .map(|lora| lora.name.clone())
        .collect();
    Others::OfBase { base_models, names }
}

/// Sets the other LoRAs each slot of LoRAs in `kinds` takes.
pub fn allow_loras(kinds: &mut [Kind], others: &Others) {
    for kind in kinds {
        if let Kind::Loras(loras) = kind {
            loras.others = others.clone();
        }
    }
}

/// The LoRA list with those `value` names switched on at their strengths, and the others off; a
/// name the list doesn't have is added, on, when the slot takes it ([`Others`]). `value` is
/// `{"name": 0.6}`, or text with `<lora:name:0.6>` in it.
pub(super) fn switch_loras(slot: &str, loras: &Loras, value: &Value) -> Result<Value, String> {
    let Some(wanted) = wanted_loras(value) else {
        return Err(format!(
            "The slot {slot} takes the LoRAs to switch on, as {{\"name\": strength}}."
        ));
    };
    let mut switched = loras.list.clone();
    let entries = match switched.get_mut("__value__") {
        Some(inner) => inner.as_array_mut(),
        None => switched.as_array_mut(),
    }
    .expect("a LoRA list");
    for entry in entries.iter_mut() {
        entry["active"] = json!(false);
    }
    let others = other_names(&loras.others);
    for (name, strength) in wanted {
        let listed = entries
            .iter()
            .position(|entry| lora_key(entry["name"].as_str().unwrap_or("")) == lora_key(&name));
        let other = others.iter().find(|o| lora_key(o) == lora_key(&name));
        if listed.is_none() && other.is_none() {
            return Err(unknown_lora(slot, &name, loras));
        }
        let Some(strength) = strength.as_f64().filter(|s| s.abs() <= MAX_LORA_STRENGTH) else {
            return Err(format!(
                "The LoRA {name} takes a strength from -{MAX_LORA_STRENGTH} to \
                 {MAX_LORA_STRENGTH}."
            ));
        };
        let at = listed.unwrap_or_else(|| {
            entries.push(json!({"name": other, "strength": strength, "active": true,
                                "expanded": false, "clipStrength": strength,
                                "selected": false, "locked": false}));
            entries.len() - 1
        });
        let entry = &mut entries[at];
        entry["active"] = json!(true);
        entry["strength"] = json!(strength);
        entry["clipStrength"] = json!(strength);
    }
    Ok(switched)
}

/// Whether a slot of LoRAs takes each LoRA `value` names: its own, and the others it may take.
/// A value that names none the way a slot is given them counts as taken: filling it in says
/// what's wrong with it.
pub(super) fn takes_loras(loras: &Loras, value: &Value) -> bool {
    let own = lora_names(&loras.list);
    let others = other_names(&loras.others);
    wanted_loras(value).is_none_or(|wanted| {
        wanted.iter().all(|(name, _)| {
            own.iter()
                .chain(others)
                .any(|known| lora_key(known) == lora_key(name))
        })
    })
}

/// The LoRAs a slot's `value` switches on, by name with its strength: `{"name": 0.6}`, or text
/// with `<lora:name:0.6>` in it. None for anything else.
pub fn wanted_loras(value: &Value) -> Option<Vec<(String, Value)>> {
    match value {
        Value::Object(map) => Some(
            map.iter()
                .map(|(name, s)| (name.clone(), s.clone()))
                .collect(),
        ),
        Value::String(text) => Some(lora_tag_values(text)),
        _ => None,
    }
}

/// The LoRAs a slot takes besides its own, by name.
fn other_names(others: &Others) -> &[String] {
    match others {
        Others::OfBase { names, .. } | Others::Unfiltered { names, .. } => names,
        Others::NotAsked | Others::NoBaseModel => &[],
    }
}

/// Why a slot of LoRAs refuses `name`: the names closest to it that it takes, or why it takes
/// only its own.
fn unknown_lora(slot: &str, name: &str, loras: &Loras) -> String {
    let own = lora_names(&loras.list);
    let listed = if own.is_empty() {
        "It has none of its own.".to_owned()
    } else {
        format!("Its LoRAs are {}.", own.join(", "))
    };
    let (others, of) = match &loras.others {
        Others::NotAsked => {
            return format!("The slot {slot} has no LoRA \"{name}\". {listed}");
        }
        Others::NoBaseModel => {
            return format!(
                "The slot {slot} has no LoRA \"{name}\", and takes no others: {NO_BASE_MODEL}. \
                 {listed}"
            );
        }
        Others::OfBase { base_models, names } => {
            (names, format!(" for {}", base_models.join(" or ")))
        }
        Others::Unfiltered { names, .. } => (names, String::new()),
    };
    let candidates: Vec<String> = own.iter().chain(others).cloned().collect();
    let closest = closest(name, &candidates, 5);
    if closest.is_empty() {
        return format!(
            "ComfyUI has no LoRA \"{name}\"{of}, nor one like it. find_loras searches those \
             the slot {slot} takes."
        );
    }
    format!(
        "ComfyUI has no LoRA \"{name}\"{of}. The closest are {}. find_loras searches them.",
        closest.join(", ")
    )
}

/// The words of a text, in lower case: its runs of letters and digits.
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// The words asked for: those of three letters or more, as "on" or "v2" match too much; all of
/// them when none is that long.
fn asked_words(text: &str) -> Vec<String> {
    let all = words(text);
    let long: Vec<String> = all
        .iter()
        .filter(|w| w.chars().count() >= 3)
        .cloned()
        .collect();
    if long.is_empty() { all } else { long }
}

/// How alike two words are, 0 to 1, by the pairs of letters they share.
pub(crate) fn alike(a: &str, b: &str) -> f64 {
    let pairs = |word: &str| -> Vec<(char, char)> {
        let chars: Vec<char> = word.chars().collect();
        chars.windows(2).map(|w| (w[0], w[1])).collect()
    };
    let (a, mut b) = (pairs(a), pairs(b));
    let total = a.len() + b.len();
    if total == 0 {
        return 0.0;
    }
    let shared = a
        .iter()
        .filter(|pair| {
            let at = b.iter().position(|p| p == *pair);
            at.map(|at| b.swap_remove(at)).is_some()
        })
        .count();
    2.0 * shared as f64 / total as f64
}

/// How well a LoRA's name matches what was asked, 0 to 1: each word asked, found in the name or
/// like one of its words.
fn likeness(asked: &[String], name: &str) -> f64 {
    if asked.is_empty() {
        return 0.0;
    }
    let whole = name.to_lowercase();
    let its = words(name);
    let each = asked.iter().map(|word| {
        if whole.contains(word.as_str()) {
            1.0
        } else {
            its.iter().map(|w| alike(word, w)).fold(0.0, f64::max)
        }
    });
    each.sum::<f64>() / asked.len() as f64
}

/// The `most` of `names` closest to `name`, the closest first.
pub(super) fn closest(name: &str, names: &[String], most: usize) -> Vec<String> {
    let asked = asked_words(lora_stem(name));
    let mut scored: Vec<(f64, &String)> = names
        .iter()
        .map(|n| (likeness(&asked, n), n))
        .filter(|(score, _)| *score >= 0.3)
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut names: Vec<String> = Vec::new();
    for (_, name) in scored {
        if !names.iter().any(|n| lora_key(n) == lora_key(name)) && names.len() < most {
            names.push(name.clone());
        }
    }
    names
}

/// The `names` that match `query`, by name alone, the best first: those that have each of its
/// words, else those alike enough. All of them for no query.
pub fn search_names(query: &str, names: &[String]) -> Vec<String> {
    let asked = asked_words(query);
    if asked.is_empty() {
        return names.to_vec();
    }
    let mut scored: Vec<(f64, &String)> = names
        .iter()
        .map(|n| (likeness(&asked, n), n))
        .filter(|(score, _)| *score >= 0.6)
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    scored.into_iter().map(|(_, name)| name.clone()).collect()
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
pub(super) fn active_loras(list: &Value) -> Map<String, Value> {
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
pub(super) fn lora_tags(list: &Value) -> String {
    active_loras(list)
        .iter()
        .map(|(name, strength)| format!("<lora:{name}:{:.2}>", strength.as_f64().unwrap_or(1.0)))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::super::workflow::tests::read;
    use super::*;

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
                 others off ({} for none): its own k2-illustria3_000000400, \
                 krea2_ta86_synthwave-style_V1.2, FieldHush_SoloLoRA_Kr2v1, or others of its \
                 base model that find_loras finds)"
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

    /// LoraManager's list as the sandbox has it, in part: two Krea 2 LoRAs, one for another base
    /// model, one whose base model it doesn't know, one the user keeps out, and one ComfyUI
    /// doesn't have.
    fn library() -> Vec<LoraInfo> {
        let lora = |name: &str, base: &str| LoraInfo {
            name: name.to_owned(),
            base_model: base.to_owned(),
            ..LoraInfo::default()
        };
        vec![
            lora("FieldHush_SoloLoRA_Kr2v1", "Krea 2"),
            lora("CrunchyBanana_Character_Jenny2", "Krea 2"),
            lora("ZIMAGE_shealynn_watson", "ZImageTurbo"),
            lora("mystery_style", "Unknown"),
            LoraInfo {
                excluded: true,
                ..lora("Krea2_kept_out", "Krea 2")
            },
            lora("not_on_disk_krea2", "Krea 2"),
        ]
    }

    fn installed() -> Vec<String> {
        [
            "FieldHush_SoloLoRA_Kr2v1",
            "CrunchyBanana_Character_Jenny2",
            "ZIMAGE_shealynn_watson",
            "mystery_style",
            "Krea2_kept_out",
            "k2-illustria3_000000400",
            "krea2_ta86_synthwave-style_V1.2",
        ]
        .map(str::to_owned)
        .to_vec()
    }

    #[test]
    fn lora_manager_s_items_say_what_each_lora_is() {
        let item = json!({
            "model_name": "[KREA2] Fictional Character - Jenny",
            "file_name": "CrunchyBanana_Character_Jenny2", "base_model": "Krea 2",
            "folder": "krea 2/fictional", "tags": ["woman", "character"],
            "civitai": {"trainedWords": ["woman", " "]}, "notes": "Best close up.",
            "usage_tips": "{\"strength\": 0.8, \"clip_strength\": 1}", "exclude": false});
        assert_eq!(
            LoraInfo::from_item(&item).unwrap(),
            LoraInfo {
                name: "CrunchyBanana_Character_Jenny2".into(),
                title: "[KREA2] Fictional Character - Jenny".into(),
                base_model: "Krea 2".into(),
                folder: "krea 2/fictional".into(),
                trigger_words: vec!["woman".into()],
                tags: vec!["woman".into(), "character".into()],
                notes: "Best close up.".into(),
                usage_tips: "strength 0.8, clip_strength 1".into(),
                excluded: false,
            }
        );
        // tips unset, and no trigger words
        let bare = json!({"file_name": "x", "usage_tips": "{}", "civitai": {}});
        assert_eq!(LoraInfo::from_item(&bare).unwrap().usage_tips, "");
        assert!(LoraInfo::from_item(&json!({"model_name": "no file"})).is_none());
    }

    #[test]
    fn a_workflow_s_base_model_is_its_description_s_else_its_own_loras() {
        let own = ["FieldHush_SoloLoRA_Kr2v1".to_owned()];
        // learned from its own LoRAs
        assert_eq!(base_models("Soft portraits.", &own, &library()), ["Krea 2"]);
        // the description's line wins, in any case, and may name more than one
        let said = "Soft portraits.\n  base model: ZImageTurbo\nBase Model: Krea 2\n";
        assert_eq!(
            base_models(said, &own, &library()),
            ["ZImageTurbo", "Krea 2"]
        );
        // a LoRA whose base model LoraManager doesn't know tells nothing
        assert!(base_models("", &["mystery_style".to_owned()], &library()).is_empty());
        assert!(base_models("Base model: unknown", &[], &library()).is_empty());
        assert!(base_models("", &[], &library()).is_empty());
    }

    #[test]
    fn the_other_loras_are_those_of_the_base_model_that_comfyui_has() {
        let own = ["FieldHush_SoloLoRA_Kr2v1".to_owned()];
        let installed = installed();
        assert_eq!(
            other_loras(Some(&installed), Ok(&library()), "", &own),
            Others::OfBase {
                base_models: vec!["Krea 2".into()],
                names: vec![
                    "FieldHush_SoloLoRA_Kr2v1".into(),
                    "CrunchyBanana_Character_Jenny2".into()
                ],
            }
        );
        // without LoraManager, any ComfyUI has
        assert_eq!(
            other_loras(Some(&installed), Err("LoraManager didn't answer"), "", &own),
            Others::Unfiltered {
                names: installed.clone(),
                why: "LoraManager didn't answer".into()
            }
        );
        // with no base model to go by, none
        assert_eq!(
            other_loras(Some(&installed), Ok(&library()), "", &[]),
            Others::NoBaseModel
        );
        // ComfyUI's LoRA loader names them with their folders and extensions
        let info = lora_info(&["krea 2/style/FieldHush_SoloLoRA_Kr2v1.safetensors"]);
        assert_eq!(
            installed_loras(&info).unwrap(),
            ["FieldHush_SoloLoRA_Kr2v1"]
        );
    }

    #[test]
    fn a_lora_list_takes_another_of_its_base_model_and_refuses_the_rest() {
        let workflow = read(&with_loras()).unwrap();
        let info = lora_info(&installed().iter().map(String::as_str).collect::<Vec<_>>());
        let mut kinds = workflow.kinds(&info).unwrap();
        let own = workflow.nominated_loras(&kinds).unwrap();
        assert_eq!(own.len(), 3);
        assert_eq!(workflow.lora_slots(&kinds), ["loras"]);
        let others = other_loras(Some(&installed()), Ok(&library()), "", &own);
        allow_loras(&mut kinds, &others);

        // another LoRA goes on the end of the list, on, as LoraManager's editor adds one
        let values = json!({"loras": {"crunchybanana_character_jenny2": 0.8, "FieldHush_SoloLoRA_Kr2v1": 1}});
        let filled = workflow.fill(&kinds, values.as_object().unwrap()).unwrap();
        let node = &filled.graph["64"]["inputs"];
        let list = node["loras"]["__value__"].as_array().unwrap();
        assert_eq!(list.len(), 4);
        assert_eq!(
            list[3],
            json!({"name": "CrunchyBanana_Character_Jenny2", "strength": 0.8, "active": true,
                   "expanded": false, "clipStrength": 0.8, "selected": false, "locked": false})
        );
        assert_eq!(
            node["text"],
            "<lora:FieldHush_SoloLoRA_Kr2v1:1.00> <lora:CrunchyBanana_Character_Jenny2:0.80>"
        );
        assert_eq!(
            filled.set["loras"],
            json!({"FieldHush_SoloLoRA_Kr2v1": 1.0, "CrunchyBanana_Character_Jenny2": 0.8})
        );

        let fill = |kinds: &[Kind], values: Value| {
            workflow
                .fill(kinds, values.as_object().unwrap())
                .unwrap_err()
        };
        // which it takes is known before filling it in: a name it doesn't may be a LoRA added
        // since ComfyUI's lists were kept
        let takes = |kinds: &[Kind], values: Value| {
            workflow.takes_loras(kinds, values.as_object().unwrap())
        };
        assert!(takes(&kinds, values));
        assert!(takes(
            &kinds,
            json!({"loras": "<lora:crunchybanana_character_jenny2:0.5>"})
        ));
        assert!(!takes(
            &kinds,
            json!({"loras": {"FieldHush_SoloLoRA_Kr2v1": 1, "jeny": 1}})
        ));
        assert!(!takes(&kinds, json!({"loras": "<lora:jeny:0.5>"})));
        // a value it can't read is left for filling in to refuse; other slots aren't LoRAs
        assert!(takes(&kinds, json!({"loras": 3, "prompt": "jeny"})));
        // a name a little off: the closest it takes
        assert_eq!(
            fill(&kinds, json!({"loras": {"jeny": 1}})),
            "ComfyUI has no LoRA \"jeny\" for Krea 2. The closest are \
             CrunchyBanana_Character_Jenny2. find_loras searches them."
        );
        // one of another base model, or one LoraManager doesn't know, isn't taken
        for name in ["ZIMAGE_shealynn_watson", "mystery_style", "Krea2_kept_out"] {
            let error = fill(&kinds, json!({"loras": {name: 1}}));
            assert!(
                error.starts_with(&format!("ComfyUI has no LoRA \"{name}\" for Krea 2")),
                "{error}"
            );
        }
        assert_eq!(
            fill(
                &kinds,
                json!({"loras": "<lora:CrunchyBanana_Character_Jenny2:9>"})
            ),
            "The LoRA CrunchyBanana_Character_Jenny2 takes a strength from -5 to 5."
        );

        // the base model unknown: only its own
        allow_loras(&mut kinds, &Others::NoBaseModel);
        let error = fill(
            &kinds,
            json!({"loras": {"CrunchyBanana_Character_Jenny2": 1}}),
        );
        assert!(
            error.starts_with(
                "The slot loras has no LoRA \"CrunchyBanana_Character_Jenny2\", and takes no \
                 others: the workflow's base model isn't known"
            ),
            "{error}"
        );
        assert!(error.ends_with(
            "Its LoRAs are k2-illustria3_000000400, \
             krea2_ta86_synthwave-style_V1.2, FieldHush_SoloLoRA_Kr2v1."
        ));

        // without LoraManager, any ComfyUI has
        let unfiltered = other_loras(Some(&installed()), Err("no"), "", &own);
        allow_loras(&mut kinds, &unfiltered);
        let values = json!({"loras": {"ZIMAGE_shealynn_watson": 0.5}});
        let filled = workflow.fill(&kinds, values.as_object().unwrap()).unwrap();
        assert_eq!(filled.set["loras"], json!({"ZIMAGE_shealynn_watson": 0.5}));
        assert_eq!(
            fill(&kinds, json!({"loras": {"not_on_disk_krea2": 1}})),
            "ComfyUI has no LoRA \"not_on_disk_krea2\". The closest are \
             krea2_ta86_synthwave-style_V1.2, Krea2_kept_out. find_loras searches them."
        );
    }

    #[test]
    fn names_are_searched_by_their_words_or_words_like_them() {
        let names = installed();
        assert_eq!(
            search_names("jenny", &names),
            ["CrunchyBanana_Character_Jenny2"]
        );
        // a word a little off, in any case
        assert_eq!(
            search_names("SYNTHWAV", &names),
            ["krea2_ta86_synthwave-style_V1.2"]
        );
        assert_eq!(
            search_names("fieldhsh solo", &names),
            ["FieldHush_SoloLoRA_Kr2v1"]
        );
        assert!(search_names("watercolor", &names).is_empty());
        assert_eq!(search_names("", &names), names);
        // the closest of all, the closest first, each once
        assert_eq!(
            closest("Jenny_Krea.safetensors", &names, 2),
            ["CrunchyBanana_Character_Jenny2", "Krea2_kept_out"]
        );
    }
}
