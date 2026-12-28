//! The settings nektar starts the model runners' servers with, `flm serve` and llama.cpp's
//! `llama-server`. They live in nektar's config file (`~/.config/nektar/config.toml`):
//!
//! ```toml
//! [flm_serve]
//! start = true                       # start flm serve with nektar, when it isn't running
//! model = "qwen3:0.6b"               # load this model at start; absent: FLM loads one on the first chat
//! ctx_len = 32768                    # --ctx-len; absent: the model's own
//! power_mode = "balanced"            # --pmode; absent: FLM's default, performance
//! extra_args = "--prefix-slots 16"   # any other options, as a shell would split them
//!
//! [llama_server]
//! start = true                       # start llama-server with nektar
//! command = "/opt/llama/llama-server"  # absent: llama-server, on PATH or in ~/.local/bin
//! models_dir = "/data/llama-models"  # nektar's llama.cpp models; absent: models in the data folder
//! idle_minutes = 30                  # free a model's memory after this long unused; absent: never
//! extra_args = "-ngl 99"             # any other options, as a shell would split them
//! url = "http://127.0.0.1:18080"     # a llama-server started elsewhere, which nektar leaves alone
//! comfyui = "http://127.0.0.1:8188"  # ComfyUI, which the chat's models share the GPU with
//! comfyui_previews = "latent2rgb"    # how ComfyUI previews a picture being made: taesd (the
//!                                    # default), latent2rgb, none, or comfyui for its own setting
//!
//! [remote_api]
//! url = "https://openrouter.ai/api/v1"  # an OpenAI-compatible API elsewhere
//! name = "OpenRouter"                # the heading of its models; absent: its host
//! models = ["openai/gpt-4.1"]        # the models to offer; absent: all that can chat
//! context = 131072                   # the context of a model its list says nothing of
//! pictures = true                    # whether such a model reads pictures
//!
//! [runpod]
//! template = "abc123"                # the user's pod template, which runs AI Toolkit
//! gpus = ["NVIDIA RTX PRO 6000 Blackwell Server Edition"]  # RunPod's ids, the first one tried
//!                                    # first; absent: both RTX PRO 6000s
//! disk_gb = 80                       # the pod's own disk, for the models
//! cap_usd = 50                       # what a pod may cost before nektar asks
//! idle_minutes = 10                  # a pod with nothing to train ends after this long
//!
//! [kokoro_server]
//! start = true                       # start Kokoro with nektar
//! command = "koko openai --ip 127.0.0.1 --port {port}"  # its command line; {port} and
//!                                    # {threads} are filled in; absent: nektar starts none
//! url = "http://127.0.0.1:8880"      # a Kokoro started elsewhere, which nektar leaves alone
//! threads = 2                        # the CPU threads it may use (OMP_NUM_THREADS, {threads})
//! voice = "af_nicole"                # the voice when a request names none
//! speed = 1.2                        # the speed when a request gives none, 0.25 to 4
//! ahead_seconds = 10                 # audio made ahead of the listener, at most
//! max_chars = 20000                  # the longest text /v1/audio/speech takes
//!
//! [telemetry]
//! enabled = true                     # send traces, logs and metrics; absent: nothing is sent
//! address = "http://192.168.50.10"   # the stores' machine on the LAN: Tempo at :4318,
//!                                    # VictoriaMetrics at :8428, VictoriaLogs at :9428
//! traces_url = "http://nuc:4318/v1/traces"  # any of the three in full, in place of the above
//! span_queue = 2048                  # spans waiting to go, at most; more are dropped
//! log_queue = 2048                   # log records waiting to go, at most
//! export_timeout_s = 5               # how long one export may take before it's dropped
//! metric_interval_s = 30             # how often metrics go
//! sampling_percent = 100             # the share of new traces kept
//! ```
//!
//! The telemetry settings are read once, at start (see `telemetry.rs`): the page shows them, and
//! a change takes a restart.
//!
//! The remote API's key isn't in the file, which is easily shared, but in `remote-api-key`
//! beside it, which only its owner can read; RunPod's is in `runpod-api-key`, the same way.
//!
//! Each table is a file of its own under `serve_settings/`, where a setting is one line: its key,
//! its default and its bounds (`table.rs`). The page's JSON has the same keys.
//!
//! Saving rewrites only the one table, so the file's other tables and comments stay, and makes
//! one change at a time, so that two made at once are both kept (`saving.rs`).
//!
//! The llama-server and Kokoro commands, and the extra arguments that could have a runner start
//! programs or write somewhere, are set in the file alone: what the page saves leaves them as they are
//! (`config_only.rs`).

mod checks;
mod fields;
mod flm;
mod kokoro;
mod llama;
mod remote;
mod runpod;
mod runpod_limits;
mod saving;
mod table;
mod telemetry;

use std::fs;
use std::io;
use std::path::Path;

use toml_edit::{DocumentMut, Item};

pub use self::flm::{ServeSettings, read, write};
pub use self::kokoro::{KokoroSettings, SPEEDS, check_voice, read_kokoro, write_kokoro};
pub use self::llama::{LlamaSettings, read_llama, write_llama};
pub use self::remote::{RemoteSettings, read_remote, write_remote};
pub use self::runpod::{RUNPOD_CAP, RunPodSettings, read_runpod, write_runpod};
pub use self::runpod_limits::RunPodLimits;
pub use self::telemetry::{TelemetrySettings, read_telemetry};

/// The largest context length nektar passes on.
const MAX_CTX_LEN: u32 = 1 << 20;
/// The remote API's key file, beside the config file.
const REMOTE_KEY_FILE: &str = "remote-api-key";
/// RunPod's key file, beside the config file.
const RUNPOD_KEY_FILE: &str = "runpod-api-key";

/// The remote API's key, from its file beside the config file at `config`; none without one.
pub fn read_remote_key(config: &Path) -> Option<String> {
    read_key(&config.with_file_name(REMOTE_KEY_FILE))
}

/// Keeps the remote API's key in its file beside the config file at `config`; none takes the
/// file away.
pub fn write_remote_key(config: &Path, key: Option<&str>) -> Result<(), String> {
    write_key(&config.with_file_name(REMOTE_KEY_FILE), key)
}

/// RunPod's key, from its file beside the config file at `config`; none without one.
pub fn read_runpod_key(config: &Path) -> Option<String> {
    read_key(&config.with_file_name(RUNPOD_KEY_FILE))
}

/// Keeps RunPod's key in its file beside the config file at `config`; none takes the file away.
pub fn write_runpod_key(config: &Path, key: Option<&str>) -> Result<(), String> {
    write_key(&config.with_file_name(RUNPOD_KEY_FILE), key)
}

/// The key in the file at `path`; none without one.
fn read_key(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    Some(text.trim().to_owned()).filter(|key| !key.is_empty())
}

/// Keeps a key in the file at `path`, which only its owner can read; none takes the file away.
fn write_key(path: &Path, key: Option<&str>) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    let shown = path.display();
    let Some(key) = key.map(str::trim).filter(|key| !key.is_empty()) else {
        return match fs::remove_file(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(format!("{shown}: {e}")),
            _ => Ok(()),
        };
    };
    let folder = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".new");
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&temporary)
        .map_err(|e| format!("{shown}: {e}"))?;
    file.write_all(format!("{key}\n").as_bytes())
        .map_err(|e| format!("{shown}: {e}"))?;
    fs::rename(&temporary, path).map_err(|e| format!("{shown}: {e}"))
}

/// Sets table `name`'s values in the config file at `path` (None takes a key away), in their
/// order, and leaves the rest of the file as it is.
fn write_table(path: &Path, name: &str, values: Vec<(&str, Option<Item>)>) -> Result<(), String> {
    let shown = path.display();
    // the file is read and replaced with no other change between the two
    let _turn = saving::turn();
    let mut doc = read_document(path)?.unwrap_or_default();
    let table = doc
        .entry(name)
        .or_insert(toml_edit::table())
        .as_table_mut()
        .ok_or_else(|| format!("{shown}: {name} must be a table"))?;
    let keys: Vec<&str> = values.iter().map(|(key, _)| *key).collect();
    for (key, item) in values {
        match item {
            Some(item) => table[key] = item,
            None => drop(table.remove(key)),
        }
    }
    // in the settings' order, whichever was set first (keys nektar doesn't know go last)
    let rank = |key: &toml_edit::Key| keys.iter().position(|k| *k == key.get());
    table.sort_values_by(|a, _, b, _| {
        rank(a)
            .unwrap_or(keys.len())
            .cmp(&rank(b).unwrap_or(keys.len()))
    });

    saving::replace(path, &doc.to_string())
}

fn read_document(path: &Path) -> Result<Option<DocumentMut>, String> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    text.parse()
        .map(Some)
        .map_err(|e| format!("{} is not valid TOML: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::kokoro::{KOKORO_VOICE, SPEECH_SPEED};
    use super::*;

    #[test]
    fn kokoro_s_settings_go_to_their_table_and_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, "# mine\n[llama_server]\nstart = false\n").unwrap();
        assert_eq!(read_kokoro(&path).unwrap(), KokoroSettings::default());
        let settings = KokoroSettings {
            start: false,
            command: Some("koko openai --ip 127.0.0.1 --port {port}".into()),
            url: None,
            threads: 3,
            voice: Some("am_michael(2)+bm_george(1)".into()),
            speed: 0.9,
            ahead_seconds: 10,
            max_chars: 5000,
        };
        write_kokoro(&path, &settings).unwrap();
        assert_eq!(read_kokoro(&path).unwrap(), settings);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("speed = 0.9"), "{text}");
        assert!(
            text.starts_with("# mine\n[llama_server]\nstart = false\n"),
            "{text}"
        );
        // defaults aren't written
        assert!(!text.contains("ahead"), "{text}");
        write_kokoro(&path, &KokoroSettings::default()).unwrap();
        assert!(!fs::read_to_string(&path).unwrap().contains("speed"));
        // a speed written without a decimal point is read all the same
        fs::write(&path, "[kokoro_server]\nspeed = 2\n").unwrap();
        assert!((read_kokoro(&path).unwrap().speed - 2.0).abs() < f64::EPSILON);
        assert_eq!(
            settings.command_line(4321),
            Some((
                "koko".to_owned(),
                ["openai", "--ip", "127.0.0.1", "--port", "4321"]
                    .map(str::to_owned)
                    .into()
            ))
        );
    }

    #[test]
    fn kokoro_s_settings_are_checked() {
        let bad = [
            json!({"threads": 0}),
            json!({"ahead_seconds": 1}),
            json!({"speed": 0.1}),
            json!({"speed": 4.5}),
            json!({"speed": "fast"}),
            json!({"max_chars": 10}),
            json!({"url": "ftp://x"}),
            json!({"voice": "af heart; rm"}),
            json!({"command": "koko openai --port 8880"}),
            json!({"command": "koko 'open"}),
        ];
        for json in bad {
            assert!(KokoroSettings::from_json(&json).is_err(), "{json}");
        }
        let good = KokoroSettings::from_json(&json!({
            "command": "podman run --rm -p 127.0.0.1:{port}:8880 -e OMP_NUM_THREADS kokoro",
            "voice": "af_sarah.4+af_nicole.6",
        }))
        .unwrap();
        assert_eq!(good.voice(), "af_sarah.4+af_nicole.6");
        assert_eq!(KokoroSettings::default().voice(), KOKORO_VOICE);
        assert!((good.speed - SPEECH_SPEED).abs() < f64::EPSILON);
    }

    fn settings() -> ServeSettings {
        ServeSettings {
            start: false,
            model: Some("qwen3:0.6b".into()),
            ctx_len: Some(32768),
            power_mode: Some("balanced".into()),
            extra_args: "--prefix-slots 16 --model-extension 'my ext.json'".into(),
        }
    }

    #[test]
    fn the_defaults_while_there_is_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nektar/config.toml");
        assert_eq!(read(&path).unwrap(), ServeSettings::default());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "[other]\nx = 1\n").unwrap();
        assert_eq!(read(&path).unwrap(), ServeSettings::default());
    }

    #[test]
    fn saved_settings_read_back_and_the_rest_of_the_file_stays() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nektar/config.toml");
        write(&path, &settings()).unwrap();
        assert_eq!(read(&path).unwrap(), settings());
        // written in the settings' order, whatever order they were set in
        let mode_only = ServeSettings {
            power_mode: Some("turbo".into()),
            ..ServeSettings::default()
        };
        let other = dir.path().join("other.toml");
        write(&other, &mode_only).unwrap();
        write(
            &other,
            &ServeSettings {
                ctx_len: Some(8),
                ..mode_only
            },
        )
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(&other).unwrap(),
            "[flm_serve]\nstart = true\nctx_len = 8\npower_mode = \"turbo\"\n"
        );

        let mine = "# my notes\n[searx]\nurl = \"http://localhost:8888\" # local\n\n";
        let saved = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, format!("{mine}{saved}")).unwrap();
        write(&path, &ServeSettings::default()).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text, format!("{mine}[flm_serve]\nstart = true\n"));
        assert_eq!(read(&path).unwrap(), ServeSettings::default());
    }

    #[test]
    fn a_broken_file_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[flm_serve\n").unwrap();
        assert!(read(&path).unwrap_err().contains("is not valid TOML"));
        assert!(write(&path, &settings()).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[flm_serve\n");

        std::fs::write(&path, "[flm_serve]\nctx_len = \"big\"\n").unwrap();
        assert!(
            read(&path)
                .unwrap_err()
                .ends_with("flm_serve.ctx_len must be a whole number")
        );
    }

    #[test]
    fn the_page_s_settings_are_checked() {
        let from = |v: Value| ServeSettings::from_json(&v);
        assert_eq!(
            from(
                json!({"start": false, "model": "qwen3:0.6b", "ctx_len": 32768,
                        "power_mode": "balanced",
                        "extra_args": "--prefix-slots 16 --model-extension 'my ext.json'"})
            ),
            Ok(settings())
        );
        assert_eq!(
            from(json!({"model": " ", "power_mode": null})),
            Ok(ServeSettings::default())
        );
        assert!(
            from(json!({"power_mode": "fast"}))
                .unwrap_err()
                .contains("not a power mode")
        );
        assert!(from(json!({"ctx_len": -1})).is_err());
        assert!(from(json!({"ctx_len": 0})).is_err());
        assert!(from(json!({"model": "--port"})).is_err());
        assert!(
            from(json!({"extra_args": "--port=1"}))
                .unwrap_err()
                .contains("sets the port")
        );
        assert!(from(json!({"extra_args": "-c 4096"})).is_err());
        assert!(
            from(json!({"extra_args": "'open"}))
                .unwrap_err()
                .contains("unclosed quote")
        );
    }

    #[test]
    fn flm_serve_s_arguments() {
        assert_eq!(
            settings().args(52625),
            [
                "serve",
                "qwen3:0.6b",
                "--port",
                "52625",
                "--ctx-len",
                "32768",
                "--pmode",
                "balanced",
                "--prefix-slots",
                "16",
                "--model-extension",
                "my ext.json"
            ]
        );
        assert_eq!(
            ServeSettings::default().args(1234),
            ["serve", "--port", "1234"]
        );
    }

    fn llama_settings() -> LlamaSettings {
        LlamaSettings {
            start: false,
            command: Some("/opt/llama/bin/llama-server".into()),
            models_dir: Some("/data/llama models".into()),
            idle_minutes: Some(30),
            extra_args: "-ngl 99 --flash-attn on".into(),
            url: None,
            comfyui: Some("http://127.0.0.1:8188".into()),
            comfyui_previews: "latent2rgb".into(),
            hand_over: true,
            keep_cache: false,
            keep_cache_from: 3,
        }
    }

    #[test]
    fn llama_server_s_settings_read_back_beside_flm_serve_s() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        assert_eq!(read_llama(&path).unwrap(), LlamaSettings::default());
        write(&path, &settings()).unwrap();
        write_llama(&path, &llama_settings()).unwrap();
        assert_eq!(read(&path).unwrap(), settings());
        assert_eq!(read_llama(&path).unwrap(), llama_settings());

        write_llama(&path, &LlamaSettings::default()).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.ends_with("[llama_server]\nstart = true\n"), "{text}");
        assert_eq!(read(&path).unwrap(), settings());

        std::fs::write(&path, "[llama_server]\nurl = \"http://127.0.0.1:18080\"\n").unwrap();
        let external = read_llama(&path).unwrap();
        assert_eq!(external.url.as_deref(), Some("http://127.0.0.1:18080"));
        std::fs::write(&path, "[llama_server]\nidle_minutes = 0\n").unwrap();
        assert!(read_llama(&path).unwrap_err().contains("idle time"));
        std::fs::write(&path, "[llama_server]\nkeep_cache_from = 0\n").unwrap();
        assert!(
            read_llama(&path)
                .unwrap_err()
                .contains("between 1 and 64 requests")
        );
    }

    #[test]
    fn the_page_s_llama_settings_are_checked() {
        let from = |v: Value| LlamaSettings::from_json(&v);
        assert_eq!(
            from(
                json!({"start": false, "command": "/opt/llama/bin/llama-server",
                        "models_dir": "/data/llama models", "idle_minutes": 30,
                        "extra_args": "-ngl 99 --flash-attn on",
                        "comfyui": "http://127.0.0.1:8188",
                        "comfyui_previews": "latent2rgb", "hand_over": true,
                        "keep_cache": false, "keep_cache_from": 3})
            ),
            Ok(llama_settings())
        );
        assert!(
            from(json!({"hand_over": true}))
                .unwrap_err()
                .contains("ComfyUI's address")
        );
        assert!(
            from(json!({"comfyui": "comfy"}))
                .unwrap_err()
                .contains("not a URL")
        );
        assert_eq!(
            from(json!({"command": "", "models_dir": null})),
            Ok(LlamaSettings::default())
        );
        assert!(
            from(json!({"models_dir": "models"}))
                .unwrap_err()
                .contains("full path")
        );
        assert!(from(json!({"idle_minutes": 0})).is_err());
        assert!(from(json!({"keep_cache_from": 65})).is_err());
        assert!(
            from(json!({"comfyui_previews": "auto"}))
                .unwrap_err()
                .contains("not a way for ComfyUI to preview")
        );
        assert!(from(json!({"url": "ftp://x"})).is_err());
        for refused in [
            "--port 9",
            "--host=0.0.0.0",
            "--models-max 2",
            "--models-preset x.ini",
            "--no-models-autoload",
            "-m model.gguf",
            "--api-key k",
            "--sleep-idle-seconds 5",
        ] {
            let why = from(json!({ "extra_args": refused })).unwrap_err();
            assert!(
                why.contains("can't be an extra argument"),
                "{refused}: {why}"
            );
        }
    }

    #[test]
    fn telemetry_is_off_until_the_file_turns_it_on() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        assert_eq!(read_telemetry(&path).unwrap(), TelemetrySettings::default());
        assert!(!read_telemetry(&path).unwrap().enabled);

        std::fs::write(
            &path,
            "[telemetry]\nenabled = true\naddress = \"http://192.168.50.10\"\n\
             logs_url = \"http://logs.lan:9999/insert/opentelemetry/v1/logs\"\n\
             span_queue = 512\nsampling_percent = 25\n",
        )
        .unwrap();
        let settings = read_telemetry(&path).unwrap();
        assert!(settings.enabled);
        assert_eq!(settings.span_queue, 512);
        assert_eq!(settings.log_queue, 2048);
        assert_eq!(settings.export_timeout_s, 5);
        assert_eq!(settings.metric_interval_s, 30);
        assert_eq!(settings.sampling_percent, 25);
        assert_eq!(
            settings.traces().as_deref(),
            Some("http://192.168.50.10:4318/v1/traces")
        );
        assert_eq!(
            settings.metrics().as_deref(),
            Some("http://192.168.50.10:8428/opentelemetry/v1/metrics")
        );
        assert_eq!(
            settings.logs().as_deref(),
            Some("http://logs.lan:9999/insert/opentelemetry/v1/logs")
        );
    }

    #[test]
    fn telemetry_s_caps_keep_to_their_bounds() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        for (line, why) in [
            (
                "span_queue = 255",
                "span_queue must be between 256 and 65536",
            ),
            (
                "log_queue = 65537",
                "log_queue must be between 256 and 65536",
            ),
            (
                "export_timeout_s = 0",
                "export_timeout_s must be between 1 and 30",
            ),
            (
                "metric_interval_s = 301",
                "metric_interval_s must be between 10 and 300",
            ),
            (
                "sampling_percent = 0",
                "sampling_percent must be between 1 and 100",
            ),
            ("address = \"nuc\"", "is not a URL"),
            ("address = \"ftp://nuc\"", "not an http"),
            ("enabled = true", "needs the stores' address"),
        ] {
            std::fs::write(&path, format!("[telemetry]\n{line}\n")).unwrap();
            let error = read_telemetry(&path).unwrap_err();
            assert!(error.contains(why), "{line}: {error}");
        }
        std::fs::write(
            &path,
            "[telemetry]\nspan_queue = 65536\nexport_timeout_s = 30\nsampling_percent = 1\n",
        )
        .unwrap();
        assert!(read_telemetry(&path).is_ok());
    }

    #[test]
    fn llama_server_s_arguments() {
        let presets = Path::new("/state/llama-models.ini");
        assert_eq!(
            llama_settings().args(41000, presets),
            [
                "--models-preset",
                "/state/llama-models.ini",
                "--models-max",
                "1",
                "--no-models-autoload",
                "--host",
                "127.0.0.1",
                "--port",
                "41000",
                "--sleep-idle-seconds",
                "1800",
                "-ngl",
                "99",
                "--flash-attn",
                "on"
            ]
        );
        assert_eq!(LlamaSettings::default().args(1, presets).len(), 9);
        assert_eq!(LlamaSettings::default().command(), "llama-server");
        assert_eq!(llama_settings().command(), "/opt/llama/bin/llama-server");
    }
}
