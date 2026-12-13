//! What ComfyUI's nodes are, for the model: those whose name, category or package match a
//! search, and one node's inputs and outputs in full, read from `/object_info`. Neither ever
//! gives the model the whole of it, which is megabytes.

use serde_json::{Map, Value};

use crate::turns::request::cut;

/// Most nodes one search lists.
const MOST_FOUND: usize = 50;
/// Most of a list's names said for an input that takes one of them.
const MOST_CHOICES: usize = 50;
/// Most of a node's or an input's description given, in characters.
const DESCRIPTION_TEXT: usize = 600;
/// Most of an answer, in characters.
const ANSWER_TEXT: usize = 16_000;

/// The nodes whose class name, display name, category or package have every word of `query`,
/// a line each.
pub fn search(info: &Value, query: &str) -> String {
    let Some(nodes) = info.as_object() else {
        return "ComfyUI said nothing of its nodes.".to_owned();
    };
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return categories(nodes);
    }
    let mut found: Vec<(&String, &Value)> = nodes
        .iter()
        .filter(|(class, node)| {
            let text = [
                class.as_str(),
                text_of(node, "display_name"),
                text_of(node, "category"),
                text_of(node, "python_module"),
            ]
            .join(" ")
            .to_lowercase();
            words.iter().all(|word| text.contains(word.as_str()))
        })
        .collect();
    found.sort_by_key(|(class, _)| class.to_lowercase());
    if found.is_empty() {
        return format!(
            "No node of ComfyUI's {} matches \"{query}\". Search with fewer or other words: a \
             word of its name, its category, or its package.",
            nodes.len()
        );
    }
    let mut lines = vec![format!(
        "{} of ComfyUI's nodes match \"{query}\"{}:",
        found.len(),
        if found.len() > MOST_FOUND {
            format!(", the first {MOST_FOUND}")
        } else {
            String::new()
        }
    )];
    lines.extend(
        found
            .iter()
            .take(MOST_FOUND)
            .map(|(class, node)| line(class, node)),
    );
    if found.len() > MOST_FOUND {
        lines.push(format!(
            "{} more: search with more words to narrow it.",
            found.len() - MOST_FOUND
        ));
    }
    lines.push("Ask for one by its class name, the first on its line, to see its inputs.".into());
    cut(&lines.join("\n"), ANSWER_TEXT)
}

/// One node in full: what it is, each of its inputs, and its outputs. Or, for a class ComfyUI
/// hasn't, why, with those it has like it.
pub fn describe(info: &Value, class: &str) -> Result<String, String> {
    let nodes = info
        .as_object()
        .ok_or("ComfyUI said nothing of its nodes.")?;
    let Some((class, node)) = nodes
        .get_key_value(class)
        .or_else(|| nodes.iter().find(|(c, _)| c.eq_ignore_ascii_case(class)))
    else {
        let like: Vec<&str> = nodes
            .iter()
            .filter(|(c, node)| {
                let wanted = class.to_lowercase();
                c.to_lowercase().contains(&wanted)
                    || text_of(node, "display_name")
                        .to_lowercase()
                        .contains(&wanted)
            })
            .map(|(c, _)| c.as_str())
            .take(10)
            .collect();
        return Err(if like.is_empty() {
            format!(
                "ComfyUI has no node \"{class}\": it isn't installed, or is named otherwise. \
                 Search for it with a word of its name."
            )
        } else {
            format!(
                "ComfyUI has no node \"{class}\". Those like it: {}.",
                like.join(", ")
            )
        });
    };
    let mut lines = vec![line(class, node)];
    let description = text_of(node, "description").trim();
    if !description.is_empty() {
        lines.push(cut(description, DESCRIPTION_TEXT));
    }
    if node["output_node"] == true {
        lines.push("It is an output node: a workflow ends with it.".to_owned());
    }
    lines.push(String::new());
    lines.push("Inputs:".to_owned());
    let mut any = false;
    for (name, spec, required) in inputs(node) {
        any = true;
        lines.push(input_line(name, spec, required));
    }
    if !any {
        lines.push("- none".to_owned());
    }
    lines.push(String::new());
    lines.push("Outputs:".to_owned());
    let outputs = outputs(node);
    if outputs.is_empty() {
        lines.push("- none".to_owned());
    }
    lines.extend(outputs);
    Ok(cut(&lines.join("\n"), ANSWER_TEXT))
}

/// How many nodes each category has, when a search has no words.
fn categories(nodes: &Map<String, Value>) -> String {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for node in nodes.values() {
        let category = text_of(node, "category");
        let top = category.split('/').next().unwrap_or_default();
        let top = if top.is_empty() { "(none)" } else { top };
        match counts.iter_mut().find(|(c, _)| c == top) {
            Some((_, n)) => *n += 1,
            None => counts.push((top.to_owned(), 1)),
        }
    }
    counts.sort();
    let listed: Vec<String> = counts
        .iter()
        .map(|(category, n)| format!("{category} ({n})"))
        .collect();
    format!(
        "ComfyUI has {} nodes, in these categories: {}. Search with a word of a node's name, \
         category or package.",
        nodes.len(),
        listed.join(", ")
    )
}

/// A node's line: its class name, display name, category and package.
fn line(class: &str, node: &Value) -> String {
    let mut text = format!("- {class}");
    let display = text_of(node, "display_name");
    if !display.is_empty() && display != class {
        text.push_str(&format!(" (\"{display}\")"));
    }
    let category = text_of(node, "category");
    if !category.is_empty() {
        text.push_str(&format!(", in {category}"));
    }
    if let Some(package) = text_of(node, "python_module").strip_prefix("custom_nodes.") {
        text.push_str(&format!(", from {package}"));
    }
    text
}

/// A node's inputs, required first, each with its spec, in the order ComfyUI shows them.
fn inputs(node: &Value) -> Vec<(&str, &Value, bool)> {
    let mut all = Vec::new();
    for (group, required) in [("required", true), ("optional", false)] {
        let Some(group_inputs) = node["input"][group].as_object() else {
            continue;
        };
        let order: Vec<&str> = node["input_order"][group]
            .as_array()
            .map(|names| names.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let mut names: Vec<&String> = group_inputs.keys().collect();
        names.sort_by_key(|name| order.iter().position(|o| o == name).unwrap_or(usize::MAX));
        for name in names {
            all.push((name.as_str(), &group_inputs[name], required));
        }
    }
    all
}

/// An input's line: what it takes, its default and limits, and what it is for.
fn input_line(name: &str, spec: &Value, required: bool) -> String {
    let options = &spec[1];
    let mut parts: Vec<String> = Vec::new();
    let choices = |list: &Value| -> String {
        let names: Vec<String> = list
            .as_array()
            .map(|names| names.iter().map(value_text).collect())
            .unwrap_or_default();
        let shown = names.iter().take(MOST_CHOICES).cloned().collect::<Vec<_>>();
        let more = names.len().saturating_sub(MOST_CHOICES);
        if names.is_empty() {
            "one of a list ComfyUI has none in".to_owned()
        } else if more > 0 {
            format!("one of {}, and {more} more", shown.join(", "))
        } else {
            format!("one of {}", shown.join(", "))
        }
    };
    let (kind, value_input) = match &spec[0] {
        list @ Value::Array(_) => (choices(list), true),
        Value::String(kind) => match kind.as_str() {
            "INT" => ("whole number".to_owned(), true),
            "FLOAT" => ("number".to_owned(), true),
            "STRING" if options["multiline"] == true => ("text, many lines".to_owned(), true),
            "STRING" => ("text".to_owned(), true),
            "BOOLEAN" => ("yes or no".to_owned(), true),
            "COMBO" => (choices(&options["options"]), true),
            other => (format!("{other}, from another node"), false),
        },
        other => (value_text(other), false),
    };
    parts.push(kind);
    if value_input {
        let range = match (options.get("min"), options.get("max")) {
            (Some(min), Some(max)) => Some(format!("{} to {}", value_text(min), value_text(max))),
            (Some(min), None) => Some(format!("at least {}", value_text(min))),
            (None, Some(max)) => Some(format!("at most {}", value_text(max))),
            (None, None) => None,
        };
        parts.extend(range);
        if let Some(step) = options.get("step") {
            parts.push(format!("step {}", value_text(step)));
        }
        if let Some(default) = options.get("default") {
            parts.push(format!("default {}", value_text(default)));
        }
        if options["forceInput"] == true {
            parts.push("from another node".to_owned());
        }
        if options["image_upload"] == true {
            parts.push("a picture in ComfyUI's input folder".to_owned());
        }
    }
    if !required {
        parts.push("optional".to_owned());
    }
    let mut text = format!("- {name}: {}", parts.join(", "));
    let tooltip = options["tooltip"].as_str().unwrap_or_default().trim();
    if !tooltip.is_empty() {
        text.push_str(&format!(". {}", cut(tooltip, DESCRIPTION_TEXT)));
    }
    text
}

/// A node's outputs: each one's type, name and what it is.
fn outputs(node: &Value) -> Vec<String> {
    let Some(kinds) = node["output"].as_array() else {
        return Vec::new();
    };
    kinds
        .iter()
        .enumerate()
        .map(|(i, kind)| {
            let kind = match kind {
                Value::String(kind) => kind.clone(),
                Value::Array(_) => "one of a list".to_owned(),
                other => value_text(other),
            };
            let mut text = format!("- {kind}");
            if let Some(name) = node["output_name"][i].as_str()
                && !name.eq_ignore_ascii_case(&kind)
            {
                text.push_str(&format!(" \"{name}\""));
            }
            if node["output_is_list"][i] == true {
                text.push_str(", a list");
            }
            if let Some(tooltip) = node["output_tooltips"][i].as_str()
                && !tooltip.trim().is_empty()
            {
                text.push_str(&format!(". {}", cut(tooltip.trim(), DESCRIPTION_TEXT)));
            }
            text
        })
        .collect()
}

/// A JSON value as the model reads it: text without its quotes.
fn value_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn text_of<'a>(node: &'a Value, key: &str) -> &'a str {
    node[key].as_str().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn info() -> Value {
        json!({
            "KSampler": {
                "input": {
                    "required": {
                        "model": ["MODEL", {}],
                        "seed": ["INT", {"default": 0, "min": 0, "max": 18446744073709551615u64,
                                         "tooltip": "The random seed."}],
                        "cfg": ["FLOAT", {"default": 8.0, "min": 0.0, "max": 100.0, "step": 0.1}],
                        "sampler_name": [["euler", "dpmpp_2m"], {}],
                    },
                },
                "input_order": {"required": ["model", "seed", "cfg", "sampler_name"]},
                "output": ["LATENT"],
                "output_name": ["LATENT"],
                "output_is_list": [false],
                "display_name": "KSampler",
                "category": "sampling",
                "python_module": "nodes",
                "description": "Uses the model to denoise a latent.",
                "output_node": false,
            },
            "OpticalRealism": {
                "input": {
                    "required": {
                        "image": ["IMAGE", {}],
                        "lens": ["COMBO", {"options": ["35mm", "85mm"], "default": "85mm"}],
                        "grain": ["FLOAT", {"default": 0.2, "min": 0.0, "max": 1.0, "step": 0.01}],
                    },
                    "optional": {
                        "note": ["STRING", {"multiline": true}],
                        "halation": ["BOOLEAN", {"default": true}],
                    },
                },
                "input_order": {"required": ["image", "lens", "grain"], "optional": ["note", "halation"]},
                "output": ["IMAGE", "MASK"],
                "output_name": ["image", "MASK"],
                "output_is_list": [false, true],
                "output_tooltips": ["The picture, through the lens.", ""],
                "display_name": "Optical Realism & Physics",
                "category": "image/postprocessing",
                "python_module": "custom_nodes.ComfyUI-Optical-Realism",
            },
            "SaveImage": {
                "input": {"required": {"images": ["IMAGE", {}]}},
                "output": [],
                "display_name": "Save Image",
                "category": "image",
                "python_module": "nodes",
                "output_node": true,
            },
        })
    }

    #[test]
    fn a_search_matches_every_word_against_name_category_and_package() {
        let info = info();
        let found = search(&info, "optical");
        assert!(
            found.starts_with("1 of ComfyUI's nodes match \"optical\":"),
            "{found}"
        );
        assert!(found.contains(
            "- OpticalRealism (\"Optical Realism & Physics\"), in image/postprocessing, from \
             ComfyUI-Optical-Realism"
        ));
        assert!(search(&info, "IMAGE").contains("- SaveImage (\"Save Image\"), in image"));
        assert!(search(&info, "image postprocessing").contains("OpticalRealism"));
        assert!(!search(&info, "image postprocessing").contains("SaveImage"));
        assert!(search(&info, "vae decode").starts_with("No node of ComfyUI's 3 matches"));
        assert_eq!(
            search(&info, "  "),
            "ComfyUI has 3 nodes, in these categories: image (2), sampling (1). Search with a \
             word of a node's name, category or package."
        );
    }

    #[test]
    fn a_long_search_is_cut_saying_how_many_more() {
        let mut many = Map::new();
        for i in 0..70 {
            many.insert(format!("Node{i:02}"), json!({"category": "test"}));
        }
        let found = search(&Value::Object(many), "node");
        assert!(found.starts_with("70 of ComfyUI's nodes match \"node\", the first 50:"));
        assert!(found.contains("- Node49") && !found.contains("- Node50"));
        assert!(found.contains("20 more: search with more words to narrow it."));
    }

    #[test]
    fn a_node_is_described_input_by_input_in_comfyui_s_order() {
        let info = info();
        assert_eq!(
            describe(&info, "OpticalRealism").unwrap(),
            "- OpticalRealism (\"Optical Realism & Physics\"), in image/postprocessing, from \
             ComfyUI-Optical-Realism\n\
             \n\
             Inputs:\n\
             - image: IMAGE, from another node\n\
             - lens: one of 35mm, 85mm, default 85mm\n\
             - grain: number, 0.0 to 1.0, step 0.01, default 0.2\n\
             - note: text, many lines, optional\n\
             - halation: yes or no, default true, optional\n\
             \n\
             Outputs:\n\
             - IMAGE. The picture, through the lens.\n\
             - MASK, a list"
        );
        let sampler = describe(&info, "ksampler").unwrap();
        assert!(sampler.contains("Uses the model to denoise a latent."));
        assert!(sampler.contains(
            "- seed: whole number, 0 to 18446744073709551615, default 0. The random seed."
        ));
        assert!(sampler.contains("- sampler_name: one of euler, dpmpp_2m\n"));
        let save = describe(&info, "SaveImage").unwrap();
        assert!(save.contains("It is an output node: a workflow ends with it."));
        assert!(save.ends_with("Outputs:\n- none"));
    }

    #[test]
    fn a_node_comfyui_hasn_t_says_so_with_those_like_it() {
        let info = info();
        assert_eq!(
            describe(&info, "Optical").unwrap_err(),
            "ComfyUI has no node \"Optical\". Those like it: OpticalRealism."
        );
        assert!(
            describe(&info, "LensBlur")
                .unwrap_err()
                .starts_with("ComfyUI has no node \"LensBlur\": it isn't installed")
        );
    }

    #[test]
    fn a_long_list_of_choices_is_cut() {
        let names: Vec<String> = (0..80).map(|i| format!("model{i}.safetensors")).collect();
        let info = json!({"Loader": {"input": {"required": {"ckpt": [names, {}]}}}});
        let text = describe(&info, "Loader").unwrap();
        assert!(text.contains("model49.safetensors, and 30 more"));
        assert!(!text.contains("model50.safetensors"));
        let none = json!({"Loader": {"input": {"required": {"ckpt": [[], {}]}}}});
        assert!(
            describe(&none, "Loader")
                .unwrap()
                .contains("- ckpt: one of a list ComfyUI has none in")
        );
    }
}
