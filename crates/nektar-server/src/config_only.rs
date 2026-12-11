//! Which of a model runner's arguments only nektar's config file may set.
//!
//! Settings saves a runner's extra arguments over HTTP, and whoever can make the page's requests
//! can save them too: a page opened through the proxy, or any program on the machine. An
//! argument that makes the runner start programs, or write or open a file, a folder or an
//! address of the caller's choosing, would hand that caller the user's account. So those are
//! taken from the config file alone, which takes the account itself to edit. Over HTTP one of
//! them can stay as the file has it, or be taken away, but not be added or changed.
//!
//! What stays Settings' to set is everything else: the numbers and switches a model runs with,
//! and the files that are part of a model's configuration (a LoRA adapter, a grammar, a chat
//! template), which the runner reads and doesn't run.
//!
//! The command that is run as `llama-server` is the same matter, and is the config file's too
//! (`llama.rs`).

use std::path::Path;

use crate::llama_options::{ExtraOption, Options};

/// What in an option's name says it starts programs, or lets the model: llama-server's tools,
/// its agent mode, its MCP servers, the ffmpeg it runs for video.
const RUNS: [&str; 10] = [
    "mcp", "tool", "agent", "ffmpeg", "exec", "cmd", "command", "script", "plugin", "hook",
];

/// Options that name a file of a model's configuration, which the runner reads.
const MODEL_FILES: [&str; 14] = [
    "--lora",
    "--lora-scaled",
    "--control-vector",
    "--control-vector-scaled",
    "--grammar-file",
    "--json-schema-file",
    "--chat-template-file",
    "--lookup-cache-static",
    "--shard",
    "--model",
    "--mmproj",
    "--model-draft",
    "--model-vocoder",
    "--hf-file",
];

/// How an option's name ends when it names a file, a folder or an address.
const NAMES_A_PLACE: [&str; 4] = ["-file", "-dir", "-path", "-url"];

/// What llama-server's help calls a value that is one.
const PLACES: [&str; 5] = ["FNAME", "FILE", "PATH", "DIR", "URL"];

/// Options whose help calls their value a file though it is none.
const NO_PLACE: [&str; 1] = ["--tts-lang"];

/// Extra arguments as words, paired: each option with its value, when it has one. With `known`,
/// llama-server's own options say which take a value; without, a word that doesn't begin an
/// option is the value of the option before it.
pub fn arguments(words: &[String], known: Option<&Options>) -> Vec<ExtraOption> {
    let is_option = |word: &str| {
        word.strip_prefix('-')
            .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_alphabetic() || c == '-'))
    };
    let mut arguments: Vec<ExtraOption> = Vec::new();
    let mut words = words.iter().peekable();
    while let Some(word) = words.next() {
        if !is_option(word) {
            // a value with no option before it: kept, to be judged as a value
            arguments.push(ExtraOption {
                option: String::new(),
                value: Some(word.clone()),
            });
            continue;
        }
        let (option, inline) = match word.split_once('=') {
            Some((option, value)) => (option.to_owned(), Some(value.to_owned())),
            None => (word.clone(), None),
        };
        let takes_value = known
            .and_then(|known| known.takes_value(&option))
            .unwrap_or_else(|| words.peek().is_some_and(|next| !is_option(next)));
        let value = match inline {
            Some(value) => Some(value),
            None if takes_value => words.next().cloned(),
            None => None,
        };
        arguments.push(ExtraOption { option, value });
    }
    arguments
}

/// Why only the config file may set `argument`; none for one Settings may set.
pub fn why(argument: &ExtraOption, known: Option<&Options>) -> Option<&'static str> {
    let option = argument.option.as_str();
    let other_names = known.and_then(|known| known.names(option));
    let names: Vec<&str> = match other_names {
        Some(names) => names.iter().map(String::as_str).collect(),
        None => vec![option],
    };
    if names
        .iter()
        .any(|name| RUNS.iter().any(|part| name.contains(part)))
    {
        return Some("it has the runner start programs, or lets the model");
    }
    if names.iter().any(|name| MODEL_FILES.contains(name)) {
        return None;
    }
    let by_name = names
        .iter()
        .any(|name| *name == "--path" || NAMES_A_PLACE.iter().any(|ending| name.ends_with(ending)));
    let by_help = !names.iter().any(|name| NO_PLACE.contains(name))
        && known
            .and_then(|known| known.value_name(option))
            .is_some_and(|value| {
                value
                    .split(|c: char| !c.is_ascii_uppercase())
                    .any(|word| PLACES.contains(&word))
            });
    let by_value = argument.value.as_deref().is_some_and(is_a_place);
    (by_name || by_help || by_value).then_some("it names a file, a folder or an address")
}

/// Whether a value reads as a path, or as an address.
fn is_a_place(value: &str) -> bool {
    ["/", "~", "./", "../", "file:", "http://", "https://"]
        .iter()
        .any(|start| value.starts_with(start))
}

/// Checks arguments saved over HTTP: `new` may have an argument only the config file may set
/// when `saved` has the very same. `key` is where the config file keeps them, as
/// `extra_args under [llama_server]`.
pub fn check(
    new: &[ExtraOption],
    saved: &[ExtraOption],
    known: Option<&Options>,
    key: &str,
    config_file: Option<&Path>,
) -> Result<(), String> {
    for argument in new {
        let Some(reason) = why(argument, known) else {
            continue;
        };
        if saved.contains(argument) {
            continue;
        }
        let shown = match (&argument.option[..], &argument.value) {
            ("", Some(value)) => value.clone(),
            (option, _) => option.to_owned(),
        };
        return Err(format!(
            "{shown} can't be set here: {reason}. Set it in {}.",
            place(key, config_file)
        ));
    }
    Ok(())
}

/// Where the config file keeps `key`, for telling the user.
pub fn place(key: &str, config_file: Option<&Path>) -> String {
    match config_file {
        Some(file) => format!("Nektar's config file, {}, as {key}", file.display()),
        None => format!("Nektar's config file, as {key}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines as llama-server b13028 prints them.
    const HELP: &str = "\
-t,    --threads N                      number of CPU threads to use during generation
-ngl,  --gpu-layers, --n-gpu-layers N   max. number of layers to store in VRAM
-fa,   --flash-attn [on|off|auto]       set Flash Attention use
--jinja, --no-jinja                     whether to use jinja templates
-s,    --seed SEED                      RNG seed (default: -1, use random seed for -1)
--lora FNAME                            path to LoRA adapter
--lora-scaled FNAME:SCALE,...           path to LoRA adapter with user defined scaling
--grammar-file FNAME                    file to read grammar from
-jf,   --json-schema-file FILE          File containing a JSON schema to constrain generations
--chat-template-file JINJA_TEMPLATE_FILE
                                        set custom jinja chat template file
--chat-template-kwargs STRING           sets additional params for the json template parser
-lcs,  --lookup-cache-static FNAME      path to static lookup cache to use for lookup decoding
-lcd,  --lookup-cache-dynamic FNAME     path to dynamic lookup cache to use for lookup decoding
--log-file FNAME                        Log to file
--log-prompts-dir PATH                  Log prompts to directory (auto-created if not present)
--slot-save-path PATH                   path to save slot kv cache (default: disabled)
--path PATH                             path to serve static files from (default: )
--media-path PATH                       directory for loading local media files
-mmu,  --mmproj-url URL                 URL to a multimodal projector file
--api-prefix PREFIX                     prefix path the server serves from, without the trailing slash
--video-ffmpeg-dir DIR                  path to the directory containing ffmpeg and ffprobe
--tools TOOL1,TOOL2,...                 experimental: whether to enable built-in tools for AI agents
--tools-runtime OPTION                  experimental: run tools in a separate runtime environment
--allow-unauthenticated-tools           allow server tools, MCP servers or MCP proxy on a non-loopback address
--mcp-servers-config PATH               experimental: path to JSON file with MCP server definitions
--mcp-servers-json JSON                 experimental: inline JSON with MCP server definitions
-ag,   --agent, -no-ag, --no-agent      whether to enable CORS proxy and all built-in tools
--ui-mcp-proxy, --webui-mcp-proxy, --no-ui-mcp-proxy, --no-webui-mcp-proxy
                                        experimental: whether to enable MCP CORS proxy
--tts-lang FNAME                        language (ISO 639-1) for audio generation
";

    fn words(text: &str) -> Vec<String> {
        shell_words::split(text).unwrap()
    }

    /// Why each of the arguments in `text` is the config file's, or none.
    fn sorted(text: &str, known: Option<&Options>) -> Vec<(String, bool)> {
        arguments(&words(text), known)
            .iter()
            .map(|argument| (argument.option.clone(), why(argument, known).is_some()))
            .collect()
    }

    fn all(text: &str, known: Option<&Options>, config_only: bool) {
        for (option, is) in sorted(text, known) {
            assert_eq!(is, config_only, "{option} in {text:?}");
        }
    }

    #[test]
    fn the_numbers_and_switches_a_model_runs_with_are_settings_to_set() {
        let known = Options::from_help(HELP);
        let plain = "-t 8 -ngl 99 --n-gpu-layers=99 -fa on --no-jinja --seed -1 --tts-lang en \
                     --chat-template-kwargs '{\"enable_thinking\": false}'";
        all(plain, Some(&known), false);
        all(plain, None, false);
    }

    #[test]
    fn so_are_the_files_of_a_model_s_configuration() {
        let known = Options::from_help(HELP);
        let files = "--lora /models/a.gguf --lora-scaled /models/a.gguf:0.5 \
                     --grammar-file ~/grammars/json.gbnf -jf /schemas/a.json \
                     --chat-template-file=/templates/a.jinja -lcs /caches/a.bin";
        all(files, Some(&known), false);
        // without llama-server's own list, a short name isn't known for its long one
        all(
            "--lora /models/a.gguf --grammar-file a.gbnf --chat-template-file=/t/a.jinja",
            None,
            false,
        );
    }

    #[test]
    fn what_has_the_runner_start_programs_is_the_config_file_s() {
        let known = Options::from_help(HELP);
        let runs = "--video-ffmpeg-dir /tmp/bin --tools all --tools-runtime none \
                    --allow-unauthenticated-tools --mcp-servers-config /tmp/mcp.json \
                    --mcp-servers-json '{\"a\": {\"command\": \"sh\"}}' --agent --webui-mcp-proxy";
        all(runs, Some(&known), true);
        all(runs, None, true);
        // by a short name too, once llama-server says whose it is
        all("-ag", Some(&known), true);
    }

    #[test]
    fn so_is_what_names_a_file_a_folder_or_an_address() {
        let known = Options::from_help(HELP);
        let places = "--log-file /home/me/.bashrc --log-prompts-dir /tmp/prompts \
                      --slot-save-path /tmp/slots --path /home/me --media-path / \
                      --mmproj-url https://example.com/a.gguf -lcd /tmp/cache.bin";
        all(places, Some(&known), true);
        all(places, None, true);
        // a relative name is one all the same, by the option's name or by what its help says
        all("--log-file log.txt", None, true);
        all("-lcd cache.bin -mmu example.com/a.gguf", Some(&known), true);
    }

    #[test]
    fn an_option_nobody_knows_is_judged_by_its_name_and_its_value() {
        all("--new-option 3 --another", None, false);
        all("--new-option /etc/passwd", None, true);
        all("--new-option=~/x", None, true);
        all(
            "--new-option ../x --o file:///x --p http://127.0.0.1/",
            None,
            true,
        );
        all("--some-plugin x --run-script", None, true);
        // a path with no option before it
        assert_eq!(sorted("/tmp/x", None), [(String::new(), true)]);
        // a path's worth of prefix is a place too: the config file can say it
        let known = Options::from_help(HELP);
        all("--api-prefix /v1", Some(&known), true);
    }

    #[test]
    fn arguments_are_paired_with_their_values() {
        let known = Options::from_help(HELP);
        let pairs = |text: &str, known: Option<&Options>| -> Vec<(String, Option<String>)> {
            arguments(&words(text), known)
                .into_iter()
                .map(|a| (a.option, a.value))
                .collect()
        };
        let expected = vec![
            ("--seed".to_owned(), Some("-1".to_owned())),
            ("--no-jinja".to_owned(), None),
            ("-t".to_owned(), Some("8".to_owned())),
            ("--lora".to_owned(), Some("a b.gguf".to_owned())),
        ];
        assert_eq!(
            pairs("--seed -1 --no-jinja -t=8 --lora 'a b.gguf'", Some(&known)),
            expected
        );
        assert_eq!(
            pairs("--seed -1 --no-jinja -t=8 --lora 'a b.gguf'", None),
            expected
        );
        // llama-server's list says that a switch takes none
        assert_eq!(
            pairs("--no-jinja /tmp/x", Some(&known)),
            [
                ("--no-jinja".to_owned(), None),
                (String::new(), Some("/tmp/x".to_owned()))
            ]
        );
    }

    #[test]
    fn over_http_one_can_stay_or_go_but_not_come_or_change() {
        let known = Options::from_help(HELP);
        let known = Some(&known);
        let args = |text: &str| arguments(&words(text), known);
        let file = Path::new("/home/me/.config/nektar/config.toml");
        let key = "extra_args under [llama_server]";
        let check =
            |new: &str, saved: &str| check(&args(new), &args(saved), known, key, Some(file));
        let saved = "-ngl 99 --log-file /tmp/llama.log --agent";

        // as it was, with other parameters changed around it, or in another order
        assert_eq!(check(saved, saved), Ok(()));
        assert_eq!(
            check(
                "--agent -t 8 --log-file=/tmp/llama.log --lora /a.gguf",
                saved
            ),
            Ok(())
        );
        // taken away
        assert_eq!(check("-ngl 99", saved), Ok(()));
        assert_eq!(check("", saved), Ok(()));

        // added, or pointed elsewhere
        assert_eq!(
            check("-ngl 99 --mcp-servers-json '{}'", saved).unwrap_err(),
            "--mcp-servers-json can't be set here: it has the runner start programs, or lets \
             the model. Set it in Nektar's config file, /home/me/.config/nektar/config.toml, as \
             extra_args under [llama_server]."
        );
        assert_eq!(
            check("--log-file /home/me/.bashrc --agent", saved).unwrap_err(),
            "--log-file can't be set here: it names a file, a folder or an address. Set it in \
             Nektar's config file, /home/me/.config/nektar/config.toml, as extra_args under \
             [llama_server]."
        );
        assert!(check("--agent", "").is_err());
        // without a config file to name
        let nowhere = super::check(&args("--agent"), &[], known, key, None).unwrap_err();
        assert!(
            nowhere
                .ends_with("Set it in Nektar's config file, as extra_args under [llama_server].")
        );
    }
}
