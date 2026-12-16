//! llama-server's options, as its `--help` lists them: to check a model's extra arguments
//! before they go into its preset, and to write them there.
//!
//! The router refuses to start, or to read its presets again, when a preset has an option it
//! doesn't know, and that would stop every model. So Nektar asks the llama-server it runs which
//! options there are (`--help` takes a few milliseconds) and refuses the others.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// One extra option of a model, as given: its name with its dashes (`-ngl`, `--temp`), and its
/// value; none for a flag. In the preset it's `ngl = 99`, or `jinja = true`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtraOption {
    pub option: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

impl ExtraOption {
    /// Its line in a preset: the option without its dashes, which llama-server reads as it reads
    /// the option itself.
    pub fn preset_line(&self) -> String {
        let key = self.option.trim_start_matches('-');
        format!("{key} = {}", self.value.as_deref().unwrap_or("true"))
    }

    /// Whether its line reads back as it is: a key llama-server's preset reader takes, and a
    /// value on one line.
    pub fn fits_a_preset(&self) -> bool {
        let key = self.option.trim_start_matches('-');
        let key_fits = key.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c));
        key_fits
            && self
                .value
                .as_deref()
                .is_none_or(|v| !v.contains(['\n', '\r']))
    }
}

/// Extra options as they're typed, quoted as a shell would need them.
pub fn command_line(options: &[ExtraOption]) -> String {
    let words = options
        .iter()
        .flat_map(|o| std::iter::once(o.option.as_str()).chain(o.value.as_deref()));
    shell_words::join(words)
}

/// An option and its other names, such as `-c` and `--ctx-size`.
#[derive(Debug)]
struct Group {
    names: Vec<String>,
    takes_value: bool,
    /// what the help calls its value, as `N` or `FNAME`
    value_name: Option<String>,
}

/// The options a llama-server knows.
#[derive(Debug)]
pub struct Options {
    groups: Vec<Group>,
    /// each name, with its dashes, and its group
    by_name: HashMap<String, usize>,
}

impl Options {
    /// Reads `llama-server --help`. Each option's line starts with its names, separated by
    /// commas, the last with what it takes (`-c,    --ctx-size N`); two spaces after a name that
    /// doesn't end in a comma begin its description.
    pub fn from_help(help: &str) -> Self {
        let mut groups = Vec::new();
        let mut by_name = HashMap::new();
        for line in help.lines().filter(|l| l.starts_with('-')) {
            let names = names_part(line);
            let mut group = Group {
                names: Vec::new(),
                takes_value: false,
                value_name: None,
            };
            for piece in names.split(',') {
                let mut words = piece.split_whitespace();
                let Some(name) = words.next() else { continue };
                let is_name = name.starts_with('-')
                    && name
                        .trim_start_matches('-')
                        .starts_with(|c: char| c.is_ascii_alphanumeric());
                if !is_name {
                    continue;
                }
                group.names.push(name.to_owned());
                if let Some(value_name) = words.next() {
                    group.takes_value = true;
                    group.value_name = Some(value_name.to_owned());
                }
            }
            if group.names.is_empty() {
                continue;
            }
            for name in &group.names {
                by_name.insert(name.clone(), groups.len());
            }
            groups.push(group);
        }
        Self { groups, by_name }
    }

    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    /// Whether llama-server has the option `name`, as `--slot-save-path`.
    pub fn knows(&self, name: &str) -> bool {
        self.by_name.contains_key(name)
    }

    fn group(&self, name: &str) -> Option<&Group> {
        self.by_name.get(name).map(|&index| &self.groups[index])
    }

    /// Every name of the option `name`, as `-ngl`, `--gpu-layers` and `--n-gpu-layers`.
    pub fn names(&self, name: &str) -> Option<&[String]> {
        self.group(name).map(|group| group.names.as_slice())
    }

    /// Whether the option `name` takes a value; none for an option llama-server hasn't.
    pub fn takes_value(&self, name: &str) -> Option<bool> {
        self.group(name).map(|group| group.takes_value)
    }

    /// What the help calls the value of the option `name`, as `FNAME`.
    pub fn value_name(&self, name: &str) -> Option<&str> {
        self.group(name)?.value_name.as_deref()
    }

    /// A model's extra arguments, split as a shell would, as options for its preset; or why
    /// they can't be.
    pub fn extra(&self, extra_args: &str) -> Result<Vec<ExtraOption>, String> {
        let words = shell_words::split(extra_args)
            .map_err(|_| "The extra arguments have an unclosed quote.".to_owned())?;
        let mut options = Vec::new();
        let mut words = words.into_iter();
        while let Some(word) = words.next() {
            let (option, inline) = match word.split_once('=') {
                Some((option, value)) => (option.to_owned(), Some(value.to_owned())),
                None => (word, None),
            };
            let Some(&index) = self.by_name.get(&option) else {
                return Err(if option.starts_with('-') {
                    format!("llama-server has no option {option}.")
                } else {
                    format!("{option} isn't an option: options start with - or --.")
                });
            };
            let group = &self.groups[index];
            if let Some(why) = group.names.iter().find_map(|name| refused(name)) {
                return Err(format!("{option} can't be an extra argument. {why}."));
            }
            let value = match (group.takes_value, inline) {
                (false, None) => None,
                (false, Some(_)) => return Err(format!("{option} takes no value.")),
                (true, Some(value)) => Some(value),
                (true, None) => Some(
                    words
                        .next()
                        .ok_or_else(|| format!("{option} needs a value."))?,
                ),
            };
            if let Some(value) = &value {
                check_value(&option, value)?;
            }
            options.push(ExtraOption { option, value });
        }
        Ok(options)
    }
}

/// The part of an option's line with its names, before its description.
fn names_part(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == b' ' && bytes[i + 1] == b' ' {
            let before = line[..i].trim_end();
            if !before.ends_with(',') {
                return before;
            }
            i += line[i..].len() - line[i..].trim_start().len();
            continue;
        }
        i += 1;
    }
    line.trim_end()
}

/// A value goes into the preset as it is, up to the end of its line or a comment.
fn check_value(option: &str, value: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err(format!("{option} needs a value."));
    }
    if value.contains(['\n', '\r', ';', '#']) {
        return Err(format!(
            "{option}'s value can't have a line break, ; or #: llama-server's presets can't hold them."
        ));
    }
    Ok(())
}

/// Why an option can't be a model's extra argument: Nektar sets it, from the run options or
/// the model's files, or it's the router's.
fn refused(name: &str) -> Option<&'static str> {
    Some(match name {
        "--ctx-size" => "Set the context size above",
        "--cache-type-k" | "--cache-type-v" => "Set the KV cache above",
        "--device" => "Choose the GPU or the CPU above",
        "--spec-type" | "--spec-draft-model" => {
            "Turn speculative decoding on above: it's there for a model with a draft model, or \
             one that drafts for itself (MTP)"
        }
        "--model" | "--mmproj" | "--hf-repo" | "--hf-file" | "--model-url" => {
            "Nektar gives llama-server the model's files"
        }
        "--alias" => "The model's name in the API is its id",
        "--host" | "--port" | "--api-key" | "--api-key-file" => {
            "Nektar sets how it talks to llama-server"
        }
        "--sleep-idle-seconds" => "Set the idle time in Settings → llama.cpp",
        "--help" | "--version" | "--list-devices" | "--cache-list" => {
            "It makes llama-server stop at once"
        }
        _ if name.starts_with("--models-") => "That's the router's, in Settings → llama.cpp",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines as llama-server b13028 prints them.
    const HELP: &str = "\
----- common params -----

-h,    --help, --usage                  print usage and exit
--version                               show version and build info
-c,    --ctx-size N                     size of the prompt context (default: 0, 0 = loaded from model)
                                        (env: LLAMA_ARG_CTX_SIZE)
-fa,   --flash-attn [on|off|auto]       set Flash Attention use ('on', 'off', or 'auto', default: 'auto')
-ctk,  --cache-type-k TYPE              KV cache data type for K
--repack, -nr, --no-repack              whether to enable weight repacking (default: enabled)
--spec-draft-type-k, -ctkd, --cache-type-k-draft TYPE
                                        KV cache data type for K for the draft model
-hf,   -hfr, --hf-repo <user>/<model>[:quant]
-mmdev, --mmproj-device DEVICE          device to use for multimodal projector
--jinja, --no-jinja                     whether to use jinja templates
-ngl,  --gpu-layers, --n-gpu-layers N   max. number of layers to store in VRAM
--temp N                                temperature (default: 0.80)
--models-max N                          for router server, maximum number of models
--chat-template-kwargs STRING           sets additional params for the json template parser
";

    #[test]
    fn the_help_lists_each_option_with_its_other_names() {
        let options = Options::from_help(HELP);
        let group = |name: &str| &options.groups[options.by_name[name]];
        assert_eq!(group("-c").names, ["-c", "--ctx-size"]);
        assert!(group("--ctx-size").takes_value);
        assert_eq!(group("-nr").names, ["--repack", "-nr", "--no-repack"]);
        assert!(!group("--no-repack").takes_value);
        assert!(group("-ctkd").takes_value, "a line with no description");
        assert_eq!(group("-hfr").names, ["-hf", "-hfr", "--hf-repo"]);
        assert_eq!(group("-mmdev").names, ["-mmdev", "--mmproj-device"]);
        assert!(group("-fa").takes_value);
        assert_eq!(group("--n-gpu-layers").names[0], "-ngl");
        assert!(!options.by_name.contains_key("-----"));
        assert!(!options.by_name.contains_key("print"));
    }

    #[test]
    fn extra_arguments_become_preset_lines() {
        let options = Options::from_help(HELP);
        let extra = options
            .extra("-ngl 99 --temp=0.6 --no-jinja -fa on --chat-template-kwargs '{\"a\": 1}'")
            .unwrap();
        let lines: Vec<String> = extra.iter().map(ExtraOption::preset_line).collect();
        assert_eq!(
            lines,
            [
                "ngl = 99",
                "temp = 0.6",
                "no-jinja = true",
                "fa = on",
                "chat-template-kwargs = {\"a\": 1}"
            ]
        );
        assert_eq!(
            command_line(&extra),
            "-ngl 99 --temp 0.6 --no-jinja -fa on --chat-template-kwargs '{\"a\": 1}'"
        );
        assert_eq!(options.extra("  ").unwrap(), []);
    }

    #[test]
    fn extra_arguments_are_refused_with_a_reason() {
        let options = Options::from_help(HELP);
        let refused = |args: &str| options.extra(args).unwrap_err();
        assert!(refused("--top-z 3").contains("no option --top-z"));
        assert!(refused("99").contains("isn't an option"));
        assert!(refused("--temp").contains("needs a value"));
        assert!(refused("--jinja=1").contains("takes no value"));
        assert!(refused("-c 4096").contains("context size above"));
        assert!(refused("-ctk q8_0").contains("KV cache above"));
        assert!(refused("-hfr x/y").contains("model's files"));
        assert!(refused("--models-max 2").contains("router's"));
        assert!(refused("-h").contains("stop at once"));
        assert!(refused("--temp '0.6 ; x'").contains("can't have"));
        assert!(refused("--temp '0.6").contains("unclosed quote"));
    }
}
