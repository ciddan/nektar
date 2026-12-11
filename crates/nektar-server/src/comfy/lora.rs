//! A slot that is a list of LoRAs: LoraManager's stacker, whose list the workflow's author
//! filled. The model switches the ones it names on, each with a strength, and the others off;
//! it can't add one the list doesn't have.

use serde_json::{Map, Value, json};

use super::workflow::{Kind, input_spec, kind_of};

/// The strongest a LoRA may be set, either way.
pub(super) const MAX_LORA_STRENGTH: f64 = 5.0;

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
pub(super) fn check_installed(info: &Value, slot: &str, list: &Value) -> Result<(), String> {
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
pub(super) fn switch_loras(slot: &str, list: &Value, value: &Value) -> Result<Value, String> {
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
}
