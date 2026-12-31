//! Why llama.cpp couldn't load a model, or stopped while it answered, as the log of the router
//! nektar runs says.
//!
//! The router starts a server for each model it loads. It writes what that server prints into
//! its own log, each line tagged with the server's port (`[ 41234] ...`), after naming the port
//! (`spawning server instance with name=MODEL on port 41234`). So the lines of a model's last
//! load can be told from the rest.
//!
//! The cause goes to the page, so only a few lines that look like errors are kept, each cut
//! short. The home folder is shown as `~`, and words that look like secrets are hidden. A model
//! that failed to load has answered no request, so its lines hold no prompt. Those of one that
//! had answered may, so of how it ended ([`ended`]) none is shown.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// How much of the log's end is read for why a load failed.
const READ_LIMIT: u64 = 1 << 20;
/// The same for how a server ended, which may have loaded its model hours before.
const ENDED_READ_LIMIT: u64 = 16 << 20;
/// How many error lines the cause has: the first ones, as the rest follow from them.
const ERROR_LINES: usize = 3;
/// How many of the server's last lines stand in when none looks like an error.
const LAST_LINES: usize = 2;
/// How long a line may be.
const LINE_CHARS: usize = 200;
/// Words in a line that make it look like an error.
const ERROR_WORDS: [&str; 7] = [
    "error",
    "failed",
    "out of memory",
    "unable to",
    "what():",
    "exception",
    "abort",
];
/// What a server that runs out of the GPU's memory writes, in lower case: CUDA and ROCm, then
/// Vulkan, then Metal.
const OUT_OF_MEMORY: [&str; 3] = ["out of memory", "outofdevicememory", "erroroutofmemory"];
/// What a hidden word is shown as.
const HIDDEN: &str = "[hidden]";

/// The lines of `model`'s last load in the router's log that say why it failed, ready to show.
/// Empty when the log doesn't have that load, or can't be read.
pub fn cause(log_file: &Path, model: &str) -> Vec<String> {
    let home = std::env::var("HOME").ok();
    read_end(log_file, READ_LIMIT)
        .map_or_else(Vec::new, |log| cause_in(&log, model, home.as_deref()))
}

/// How a model's server ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    OutOfMemory,
    /// stopped by the router, or by something else that went wrong
    Otherwise,
}

/// How the server of `model`'s last load ended, by the router's log; none when the log doesn't
/// say that it did.
pub fn ended(log_file: &Path, model: &str) -> Option<Ended> {
    ended_in(&read_end(log_file, ENDED_READ_LIMIT)?, model)
}

/// A path as the page shows it: under the home folder, from `~`.
pub fn shown_path(path: &Path) -> String {
    let home = std::env::var("HOME").ok();
    with_home_as_tilde(&path.display().to_string(), home.as_deref())
}

/// The end of the log, at most `limit` bytes, from its first whole line.
fn read_end(log_file: &Path, limit: u64) -> Option<String> {
    let mut file = File::open(log_file).ok()?;
    let length = file.metadata().ok()?.len();
    let start = length.saturating_sub(limit);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    if start == 0 {
        return Some(text);
    }
    // the first line was cut where the read began
    Some(
        text.split_once('\n')
            .map_or_else(String::new, |(_, rest)| rest.to_owned()),
    )
}

fn cause_in(log: &str, model: &str, home: Option<&str>) -> Vec<String> {
    let lines = server_lines(log, model);
    let mut shown: Vec<String> = Vec::new();
    for line in &lines {
        let line = clean(line, home);
        let lower = line.to_lowercase();
        if ERROR_WORDS.iter().any(|word| lower.contains(word)) && !shown.contains(&line) {
            shown.push(line);
        }
        if shown.len() == ERROR_LINES {
            return shown;
        }
    }
    if !shown.is_empty() {
        return shown;
    }
    let written: Vec<String> = lines
        .iter()
        .map(|line| clean(line, home))
        .filter(|line| !line.is_empty())
        .collect();
    written[written.len().saturating_sub(LAST_LINES)..].to_vec()
}

fn ended_in(log: &str, model: &str) -> Option<Ended> {
    let (_, since) = last_load(log, model)?;
    // the router says so once it has read all the server wrote
    let exited = format!("instance name={model} exited with status ");
    if !since.iter().any(|line| line.contains(&exited)) {
        return None;
    }
    let out_of_memory = server_lines(log, model).iter().any(|line| {
        let line = line.to_lowercase();
        OUT_OF_MEMORY.iter().any(|words| line.contains(words))
    });
    Some(if out_of_memory {
        Ended::OutOfMemory
    } else {
        Ended::Otherwise
    })
}

/// What the router says as it starts a model's server.
const SPAWNING: &str = "spawning server instance with name=";

/// The port of the server of `model`'s last load, and the log's lines since it started.
fn last_load<'a>(log: &'a str, model: &str) -> Option<(u16, Vec<&'a str>)> {
    let named = format!("{SPAWNING}{model} on port ");
    let mut lines: Vec<&str> = log.lines().collect();
    let (start, port) = lines.iter().enumerate().rev().find_map(|(at, line)| {
        let (_, port) = line.split_once(&named)?;
        Some((at, port.trim().parse::<u16>().ok()?))
    })?;
    Some((port, lines.split_off(start + 1)))
}

/// What the server of `model`'s last load wrote, untagged.
fn server_lines<'a>(log: &'a str, model: &str) -> Vec<&'a str> {
    let Some((port, lines)) = last_load(log, model) else {
        return Vec::new();
    };
    let tag = format!("[{port:>5}] ");
    let another = format!(" on port {port}");
    lines
        .into_iter()
        // a later server on the same port is another model's
        .take_while(|line| !(line.contains(SPAWNING) && line.trim_end().ends_with(&another)))
        .filter_map(|line| line.find(&tag).map(|at| &line[at + tag.len()..]))
        .collect()
}

/// A line as the page may show it: without colours or control characters, the home folder as
/// `~`, secrets hidden, and cut short.
fn clean(line: &str, home: Option<&str>) -> String {
    let plain = without_escapes(line);
    let line = hide_secrets(&with_home_as_tilde(plain.trim(), home));
    if line.chars().count() <= LINE_CHARS {
        return line;
    }
    let mut cut: String = line.chars().take(LINE_CHARS - 1).collect();
    cut.push('…');
    cut
}

/// The text without terminal escapes (`ESC [ ... letter`) and other control characters.
fn without_escapes(line: &str) -> String {
    let mut plain = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                // parameters, then the one character that ends it
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
        } else if c == '\t' {
            plain.push(' ');
        } else if !c.is_control() {
            plain.push(c);
        }
    }
    plain
}

fn with_home_as_tilde(text: &str, home: Option<&str>) -> String {
    let Some(home) = home
        .map(|h| h.trim_end_matches('/'))
        .filter(|h| !h.is_empty())
    else {
        return text.to_owned();
    };
    // only the folder itself or what's in it, not `/home/ann` in `/home/anna`
    let mut shown = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(home) {
        let after = &rest[at + home.len()..];
        shown.push_str(&rest[..at]);
        if after.is_empty() || after.starts_with(['/', ' ', '\'', '"', ',', ')', ':']) {
            shown.push('~');
        } else {
            shown.push_str(home);
        }
        rest = after;
    }
    shown.push_str(rest);
    shown
}

/// Hides access tokens and keys, and makes each run of spaces one: `hf_...` and `sk-...` words, the word after `--api-key`,
/// `--hf-token` or `Bearer`, and the value of `api_key=`, `token=` and the like.
fn hide_secrets(line: &str) -> String {
    const NAMES: [&str; 4] = ["--api-key", "--hf-token", "-hft", "bearer"];
    let mut words: Vec<String> = Vec::new();
    let mut hide_next = false;
    for word in line.split_whitespace() {
        let bare = word.trim_matches(|c: char| !(c.is_alphanumeric() || "_-".contains(c)));
        let shown = if hide_next && !bare.is_empty() {
            HIDDEN.to_owned()
        } else if looks_like_token(bare) {
            word.replace(bare, HIDDEN)
        } else if let Some((name, _)) = word
            .split_once('=')
            .filter(|(name, _)| is_secret_name(name))
        {
            format!("{name}={HIDDEN}")
        } else {
            word.to_owned()
        };
        hide_next = NAMES.contains(&bare.to_lowercase().as_str());
        words.push(shown);
    }
    words.join(" ")
}

fn looks_like_token(word: &str) -> bool {
    ["hf_", "sk-"]
        .iter()
        .any(|prefix| word.starts_with(prefix) && word.len() >= 20)
}

fn is_secret_name(name: &str) -> bool {
    let name = name
        .trim_start_matches('-')
        .to_lowercase()
        .replace('-', "_");
    ["api_key", "token", "hf_token", "password", "secret"]
        .iter()
        .any(|secret| name.ends_with(secret))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: Option<&str> = Some("/home/ann");

    /// A router's log of a load, as llama.cpp writes it: what the router says, and the server's
    /// lines tagged with its port.
    fn load(model: &str, port: u16, server: &[&str]) -> String {
        let mut log = format!(
            "srv          load: spawning server instance with name={model} on port {port}\n\
             srv          load: spawning server instance with args:\n\
             srv          load:   /usr/bin/llama-server\n"
        );
        for line in server {
            log.push_str(&format!("[{port:>5}] {line}\n"));
        }
        log
    }

    #[test]
    fn the_first_error_lines_of_the_model_s_server_say_why() {
        let log = load(
            "gemma",
            41234,
            &[
                "load_tensors: loading model tensors, this can take a while... (mmap = true)",
                "load_tensors: tensor 'token_embd.weight' (q4_K) cannot be used with preferred buffer type CUDA_Host, using CPU instead",
                "ggml_backend_cuda_buffer_type_alloc_buffer: allocating 9000.00 MiB on device 0: cudaMalloc failed: out of memory",
                "alloc_tensor_range: failed to allocate CUDA0 buffer of size 9437184000",
                "llama_model_load: error loading model: unable to allocate CUDA0 buffer",
                "llama_model_load_from_file_impl: failed to load model",
                "main: exiting due to model loading error",
            ],
        );
        assert_eq!(
            cause_in(&log, "gemma", HOME),
            [
                "ggml_backend_cuda_buffer_type_alloc_buffer: allocating 9000.00 MiB on device 0: cudaMalloc failed: out of memory",
                "alloc_tensor_range: failed to allocate CUDA0 buffer of size 9437184000",
                "llama_model_load: error loading model: unable to allocate CUDA0 buffer",
            ]
        );

        let log = load(
            "odd",
            41300,
            &[
                "llama_model_loader: loaded meta data with 30 key-value pairs and 291 tensors from /home/ann/models/odd.gguf (version GGUF V3 (latest))",
                "llama_model_load: error loading model: error loading model architecture: unknown model architecture: 'odd'",
                "llama_model_load: error loading model: error loading model architecture: unknown model architecture: 'odd'",
            ],
        );
        assert_eq!(
            cause_in(&log, "odd", HOME),
            [
                "llama_model_load: error loading model: error loading model architecture: unknown model architecture: 'odd'"
            ],
            "a line said twice is shown once"
        );
    }

    #[test]
    fn only_the_last_load_of_the_model_and_its_own_port_count() {
        let mut log = load("gemma", 41234, &["error: an old failure"]);
        log.push_str(&load("gemma", 41240, &["loading..."]));
        // another model loads meanwhile, its lines between this one's
        log.push_str("srv          load: spawning server instance with name=qwen on port 41250\n");
        log.push_str("[41250] error: qwen's own trouble\n");
        log.push_str(
            "[41240] terminate called after throwing an instance of 'std::runtime_error'\n",
        );
        log.push_str("[41240]   what():  failed to open GGUF file\n");
        // a later server on the same port is another's
        log.push_str("srv          load: spawning server instance with name=qwen on port 41240\n");
        log.push_str("[41240] error: also qwen's\n");
        assert_eq!(
            cause_in(&log, "gemma", HOME),
            [
                "terminate called after throwing an instance of 'std::runtime_error'",
                "what(): failed to open GGUF file"
            ]
        );
        // a model whose name another begins with isn't that one
        assert!(cause_in(&log, "gem", HOME).is_empty());
        assert!(cause_in("no router here\n", "gemma", HOME).is_empty());
    }

    #[test]
    fn a_server_that_ran_out_of_memory_while_it_answered_is_told_from_others() {
        let answered = [
            "srv  update_slots: all slots are idle",
            "/llama.cpp/ggml/src/ggml-cuda/ggml-cuda.cu:115: CUDA error",
            "0.32.500.227 E ggml_cuda_compute_forward: MUL_MAT failed",
            "0.32.500.236 E CUDA error: out of memory",
            "#3  0x00007f in ggml_abort () from /llama.cpp/libggml-base.so",
        ];
        let exited = "srv           run: instance name=gemma exited with status 1\n";
        let mut log = load("gemma", 41234, &answered);
        assert_eq!(
            ended_in(&log, "gemma"),
            None,
            "the router says when it ends"
        );
        log.push_str(exited);
        assert_eq!(ended_in(&log, "gemma"), Some(Ended::OutOfMemory));
        assert_eq!(ended_in(&log, "gem"), None, "another model's");

        // loaded again, it runs, until it ends for another reason
        log.push_str(&load("gemma", 41240, &["loading..."]));
        assert_eq!(ended_in(&log, "gemma"), None);
        // meanwhile another model's server runs out of memory
        log.push_str("[41250] CUDA error: out of memory\n");
        log.push_str("srv           run: instance name=qwen exited with status 1\n");
        assert_eq!(ended_in(&log, "gemma"), None);
        log.push_str(exited);
        assert_eq!(ended_in(&log, "gemma"), Some(Ended::Otherwise));

        for said in [
            "vk::Queue::submit: ErrorOutOfDeviceMemory",
            "error: Insufficient Memory (kIOGPUCommandBufferCallbackErrorOutOfMemory)",
        ] {
            let log = load("gemma", 41234, &[said]) + exited;
            assert_eq!(ended_in(&log, "gemma"), Some(Ended::OutOfMemory), "{said}");
        }
    }

    #[test]
    fn with_no_error_line_the_server_s_last_lines_stand_in() {
        let log = load(
            "gemma",
            41234,
            &["one", "two", "", "Illegal instruction (core dumped)"],
        );
        assert_eq!(
            cause_in(&log, "gemma", HOME),
            ["two", "Illegal instruction (core dumped)"]
        );
        assert!(cause_in(&load("gemma", 41234, &[]), "gemma", HOME).is_empty());
    }

    #[test]
    fn lines_are_cut_short_and_lose_colours_and_secrets() {
        let long = format!("error: {}", "x".repeat(300));
        let log = load(
            "gemma",
            41234,
            &[
                &long,
                "\u{1b}[31merror\u{1b}[0m: failed to open /home/ann/models/a.gguf\r",
                "error: download failed: Authorization: Bearer hf_abcdefghijklmnopqrstuvwxyz token=s3cret --api-key k3y sk-0123456789abcdefghij",
            ],
        );
        let cause = cause_in(&log, "gemma", HOME);
        assert_eq!(cause[0].chars().count(), LINE_CHARS);
        assert!(cause[0].ends_with('…'));
        assert_eq!(cause[1], "error: failed to open ~/models/a.gguf");
        assert_eq!(
            cause[2],
            "error: download failed: Authorization: Bearer [hidden] token=[hidden] --api-key [hidden] [hidden]"
        );
    }

    #[test]
    fn the_home_folder_is_shown_as_a_tilde() {
        assert_eq!(
            with_home_as_tilde("/home/ann/.local/state/nektar/llama-server.log", HOME),
            "~/.local/state/nektar/llama-server.log"
        );
        assert_eq!(with_home_as_tilde("/home/anna/x", HOME), "/home/anna/x");
        assert_eq!(
            with_home_as_tilde("in '/home/ann'", Some("/home/ann/")),
            "in '~'"
        );
        assert_eq!(with_home_as_tilde("/home/ann/x", None), "/home/ann/x");
    }

    #[test]
    fn the_end_of_a_long_log_is_read_from_a_whole_line() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("llama-server.log");
        let mut log = "x".repeat(usize::try_from(READ_LIMIT).unwrap() + 10);
        log.push('\n');
        log.push_str(&load("gemma", 41234, &["error: too old a llama.cpp"]));
        std::fs::write(&file, &log).unwrap();
        let end = read_end(&file, READ_LIMIT).unwrap();
        assert!(end.starts_with("srv "), "{}", &end[..20]);
        assert_eq!(cause(&file, "gemma"), ["error: too old a llama.cpp"]);
        assert!(cause(&dir.path().join("none.log"), "gemma").is_empty());
    }
}
