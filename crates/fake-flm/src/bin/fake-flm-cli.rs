//! A stand-in for the `flm` command: the `version`, `list`, `pull` and `remove` that nektar runs,
//! over the catalog `FLM_CONFIG_PATH` names and the model root `FLM_MODEL_PATH` names.
//!
//!     fake-flm-cli version
//!     fake-flm-cli list --json --filter all
//!     fake-flm-cli pull TAG
//!     fake-flm-cli remove TAG
//!     fake-flm-cli serve [TAG] --port PORT [OPTION VALUE]...
//!
//! `serve` runs the stand-in flm serve (the fake-flm crate's) on PORT, after printing the
//! arguments it was given. With `--fake-fail` among them, it fails at once instead.
//!
//! A model is installed when every file its entry lists (else config.json) is in its folder, and
//! its base model's too. A pull writes the missing files slowly (4 KiB every 80 ms; 128 KiB a
//! file, 16 KiB for vision.bin), growing each as `NAME.part`, and prints FLM's progress lines.
//!
//! What can go wrong is set per catalog entry:
//!
//! - `fake_pull_failure`: the pull fails a file's size or hash check (or `FAKE_FLM_PULL=integrity`)
//! - `fake_pull_unready`: the pull stops after one file but exits 0 (or `FAKE_FLM_PULL=unready`)
//! - `fake_omit_total`: the pull doesn't print its plan
//! - `fake_config_version`: the config.json it writes targets that FastFlowLM; "1.0.15" is newer
//!   than this one, so the model won't count as installed
//! - `fake_inventory_unavailable`: after the pull, `list` fails until `.inventory-unavailable` in
//!   the model folder's parent is deleted
//! - `fake_remove_failure`: `remove` leaves the folder (or `FAKE_FLM_REMOVE=failure`)
//! - `fake_remove_seconds`: `remove` takes that long
//! - `fake_remove_held`: `remove` puts up the file named here, and waits until it is taken away

use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread::sleep;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

const MIB: f64 = 1024.0 * 1024.0;
const CHUNK: usize = 4096;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    if args == ["version"] {
        println!("FLM v1.0.14");
        return ExitCode::SUCCESS;
    }
    if args.first() == Some(&"serve") {
        return serve(&args[1..]);
    }
    let catalog = match read_catalog() {
        Ok(catalog) => catalog,
        Err(error) => {
            eprintln!("fake-flm-cli: {error}");
            return ExitCode::from(2);
        }
    };
    match args[..] {
        ["list", "--json", "--filter", "all"] => catalog.list(),
        ["pull", tag] if catalog.entries.contains_key(tag) => catalog.pull_with_base(tag),
        ["remove", tag] if catalog.entries.contains_key(tag) => catalog.remove(tag),
        _ => {
            eprintln!("unexpected arguments: {args:?}");
            ExitCode::from(2)
        }
    }
}

/// The stand-in flm serve on the port the arguments name, until it is stopped.
fn serve(args: &[&str]) -> ExitCode {
    println!("[FLM]  serve {}", args.join(" "));
    if args.contains(&"--fake-fail") {
        println!("[FLM]  Error: the NPU is busy");
        return ExitCode::FAILURE;
    }
    let port = args
        .iter()
        .position(|a| *a == "--port")
        .and_then(|i| args.get(i + 1))
        .and_then(|p| p.parse::<u16>().ok());
    let Some(port) = port else {
        eprintln!("serve needs --port");
        return ExitCode::from(2);
    };
    let runtime = tokio::runtime::Runtime::new().expect("a runtime");
    runtime.block_on(async {
        let flm = match fake_flm::FakeFlm::start(port).await {
            Ok(flm) => flm,
            Err(error) => {
                println!("[FLM]  Error: port {port}: {error}");
                return ExitCode::FAILURE;
            }
        };
        println!("[FLM]  Listening on {}", flm.url());
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                .expect("a SIGTERM handler");
        terminate.recv().await;
        println!("[FLM]  Stopped");
        ExitCode::SUCCESS
    })
}

struct Catalog {
    /// where the model folders are
    model_dir: PathBuf,
    /// catalog entries by tag
    entries: Map<String, Value>,
}

fn read_catalog() -> Result<Catalog, String> {
    let var = |name: &str| std::env::var_os(name).ok_or(format!("{name} is not set"));
    let path = PathBuf::from(var("FLM_CONFIG_PATH")?);
    let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let data: Value =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let model_path = data["model_path"].as_str().unwrap_or("models");
    let model_dir = PathBuf::from(var("FLM_MODEL_PATH")?).join(model_path);
    let mut entries = Map::new();
    for (family, sizes) in data["models"].as_object().into_iter().flatten() {
        for (size, entry) in sizes.as_object().into_iter().flatten() {
            entries.insert(format!("{family}:{size}"), entry.clone());
        }
    }
    Ok(Catalog { model_dir, entries })
}

fn flag(entry: &Value, name: &str) -> bool {
    entry
        .get(name)
        .is_some_and(|v| v.as_bool().unwrap_or(!v.is_null()))
}

fn env_is(name: &str, value: &str) -> bool {
    std::env::var(name).is_ok_and(|v| v == value)
}

/// The size a file of a model gets.
fn file_size(name: &str, config: &str) -> usize {
    match name {
        "config.json" => config.len(),
        "vision.bin" => 16384,
        _ => 131072,
    }
}

impl Catalog {
    fn folder(&self, entry: &Value) -> PathBuf {
        self.model_dir
            .join(entry["name"].as_str().unwrap_or_default())
    }

    fn files(entry: &Value) -> Vec<&str> {
        match entry["files"].as_array() {
            Some(files) => files.iter().filter_map(Value::as_str).collect(),
            None => vec!["config.json"],
        }
    }

    fn files_present(&self, entry: &Value) -> bool {
        let folder = self.folder(entry);
        let config = fs::read_to_string(folder.join("config.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok());
        if config.is_some_and(|config| config["flm_version"] == "1.0.15") {
            return false;
        }
        Self::files(entry)
            .iter()
            .all(|file| folder.join(file).is_file())
    }

    fn list(&self) -> ExitCode {
        if self.model_dir.join(".inventory-unavailable").exists() {
            eprintln!("inventory temporarily unavailable");
            return ExitCode::FAILURE;
        }
        let models: Vec<Value> = self
            .entries
            .iter()
            .map(|(tag, entry)| {
                let base = entry["base_model"].as_str().filter(|b| !b.is_empty());
                let base_present = base.is_none_or(|base| {
                    self.entries
                        .get(base)
                        .is_some_and(|b| self.files_present(b))
                });
                let mut row = entry.as_object().cloned().unwrap_or_default();
                row.insert("name".into(), json!(tag));
                row.insert("model".into(), json!(tag));
                row.insert(
                    "installed".into(),
                    json!(self.files_present(entry) && base_present),
                );
                Value::Object(row)
            })
            .collect();
        println!("{}", json!({"models": models}));
        ExitCode::SUCCESS
    }

    /// Pulls a model's base model first, as FLM does.
    fn pull_with_base(&self, tag: &str) -> ExitCode {
        let entry = &self.entries[tag];
        if let Some(base) = entry["base_model"]
            .as_str()
            .filter(|b| self.entries.contains_key(*b))
        {
            let exit = self.pull(base, &self.entries[base]);
            if exit != ExitCode::SUCCESS {
                return exit;
            }
        }
        self.pull(tag, entry)
    }

    /// Pulls one model's missing files: those its entry lists.
    fn pull(&self, tag: &str, entry: &Value) -> ExitCode {
        let folder = self.folder(entry);
        if let Err(error) = fs::create_dir_all(&folder) {
            eprintln!("{}: {error}", folder.display());
            return ExitCode::FAILURE;
        }
        if flag(entry, "fake_pull_failure") || env_is("FAKE_FLM_PULL", "integrity") {
            println!("[FLM]  Downloaded file size or hash did not match.");
            for attempt in 1..=4 {
                println!("[FLM]  Download failed (attempt {attempt})");
            }
            return ExitCode::FAILURE;
        }
        let config = match entry["fake_config_version"].as_str() {
            Some(version) => format!("{{\"flm_version\": \"{version}\"}}"),
            None => "{}".to_owned(),
        };
        let listed = entry["files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str);
        let files: Vec<&str> = listed.filter(|name| !folder.join(name).is_file()).collect();

        let mut out = std::io::stdout();
        // written at once: Nektar keeps the last few blocks it reads
        let mut head = format!(
            "[FLM]  Model: {tag}\n[FLM]  Name: {}\n",
            entry["name"].as_str().unwrap_or("")
        );
        if !files.is_empty() && !flag(entry, "fake_omit_total") {
            let total: usize = files.iter().map(|name| file_size(name, &config)).sum();
            let _ = writeln!(
                head,
                "[FLM]  Files to download ({:.2} MB):",
                total as f64 / MIB
            );
            for name in &files {
                let _ = writeln!(
                    head,
                    "  - {name} ({:.2} MB)",
                    file_size(name, &config) as f64 / MIB
                );
            }
        }
        let _ = out.write_all(head.as_bytes());
        let _ = out.flush();
        for (i, name) in files.iter().enumerate() {
            let _ = writeln!(out, "[FLM]  Downloading {}/{}: {name}", i + 1, files.len());
            let _ = out.flush();
            let target_file = folder.join(name);
            if *name == "config.json" {
                if let Err(error) = fs::write(&target_file, &config) {
                    eprintln!("{}: {error}", target_file.display());
                    return ExitCode::FAILURE;
                }
                continue;
            }
            if let Err(error) = download(&target_file, file_size(name, &config)) {
                eprintln!("{}: {error}", target_file.display());
                return ExitCode::FAILURE;
            }
            if flag(entry, "fake_pull_unready") || env_is("FAKE_FLM_PULL", "unready") {
                println!("the file was left incomplete");
                return ExitCode::SUCCESS;
            }
            let mut part = target_file.as_os_str().to_owned();
            part.push(".part");
            if let Err(error) = fs::rename(&part, &target_file) {
                eprintln!("{}: {error}", target_file.display());
                return ExitCode::FAILURE;
            }
        }
        if flag(entry, "fake_inventory_unavailable") {
            let _ = fs::File::create(self.model_dir.join(".inventory-unavailable"));
        }
        println!("[FLM]  All files verified successfully.");
        ExitCode::SUCCESS
    }

    fn remove(&self, tag: &str) -> ExitCode {
        let entry = &self.entries[tag];
        if let Some(seconds) = entry["fake_remove_seconds"].as_f64() {
            sleep(Duration::from_secs_f64(seconds));
        }
        if let Some(sign) = entry["fake_remove_held"].as_str().map(Path::new) {
            wait_until_taken(sign);
        }
        let folder = self.folder(entry);
        if flag(entry, "fake_remove_failure") || env_is("FAKE_FLM_REMOVE", "failure") {
            println!("[ERROR]  Failed to remove model directory.");
        } else if folder.is_dir()
            && let Err(error) = fs::remove_dir_all(&folder)
        {
            eprintln!("{}: {error}", folder.display());
            return ExitCode::FAILURE;
        }
        ExitCode::SUCCESS
    }
}

/// Puts up the file `sign`, and waits until the test takes it away (two minutes at most, for a
/// test that is gone).
fn wait_until_taken(sign: &Path) {
    let up = fs::write(sign, "").is_ok();
    let since = Instant::now();
    while up && sign.exists() && since.elapsed() < Duration::from_mins(2) {
        sleep(Duration::from_millis(10));
    }
}

/// Grows `TARGET.part` to `size` bytes, a chunk at a time, continuing what is there.
fn download(target: &Path, size: usize) -> std::io::Result<()> {
    let mut part = target.as_os_str().to_owned();
    part.push(".part");
    let mut file = OpenOptions::new().create(true).append(true).open(&part)?;
    let mut remaining =
        size.saturating_sub(usize::try_from(file.metadata()?.len()).unwrap_or(usize::MAX));
    let chunk = [b'x'; CHUNK];
    while remaining > 0 {
        sleep(Duration::from_millis(80));
        let n = remaining.min(CHUNK);
        file.write_all(&chunk[..n])?;
        remaining -= n;
    }
    Ok(())
}
