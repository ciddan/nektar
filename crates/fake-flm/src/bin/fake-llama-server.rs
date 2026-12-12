//! The stand-in llama.cpp router, for working on the page without a GPU:
//!
//!     cargo run -p fake-flm --bin fake-llama-server -- [--port 18080] [--load-time 2]
//!
//! It takes llama-server's router options as nektar starts it: `--models-preset FILE` lists that
//! file's models instead of the stand-in's own, and reads it again on `GET /models?reload=1`;
//! `--host`, `--models-max`, `--no-models-autoload`, `--sleep-idle-seconds` and any other option
//! are taken and ignored. It prints what it was started with first, for the tests to check.
//! It logs each load as llama.cpp's router does. `--fake-fail` makes it stop at once, with an
//! error. `--help` lists some of llama-server's options, as it does.

use std::time::Duration;

use fake_flm::{FakeLlama, LLAMA_HELP, presets_from};

const USAGE: &str = "usage: fake-llama-server [--port 18080] [--load-time SECONDS] \
                     [--models-preset FILE] [--fake-fail] [llama-server's options]";

#[tokio::main]
async fn main() {
    let given: Vec<String> = std::env::args().skip(1).collect();
    if given.iter().any(|a| a == "--help" || a == "-h") {
        print!("{LLAMA_HELP}");
        return;
    }
    println!("fake llama-server: started with {}", given.join(" "));
    let mut port: u16 = 18080;
    let mut load_time = Duration::from_secs(2);
    let mut presets = None;
    let mut slot_dir = None;
    let mut args = given.into_iter();
    while let Some(option) = args.next() {
        let parsed = match option.as_str() {
            "--port" => args
                .next()
                .and_then(|v| v.parse().ok())
                .map(|p| port = p)
                .is_some(),
            "--load-time" => args
                .next()
                .and_then(|v| v.parse().ok())
                .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok())
                .map(|t| load_time = t)
                .is_some(),
            "--models-preset" => args.next().map(|file| presets = Some(file)).is_some(),
            "--slot-save-path" => args.next().map(|dir| slot_dir = Some(dir)).is_some(),
            "--fake-fail" => {
                eprintln!("fake llama-server: failing, as asked");
                std::process::exit(1);
            }
            // the router's own options, and others
            "--host" | "--models-max" | "--sleep-idle-seconds" => args.next().is_some(),
            _ => true,
        };
        if !parsed {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    }

    let started = match &presets {
        Some(file) => match std::fs::read_to_string(file) {
            Ok(text) => FakeLlama::start_with(port, presets_from(&text)).await,
            Err(error) => {
                eprintln!("fake llama-server: preset file {file}: {error}");
                std::process::exit(1);
            }
        },
        None => FakeLlama::start(port).await,
    };
    let llama = started.unwrap_or_else(|error| {
        eprintln!("fake-llama-server: could not listen on {port}: {error}");
        std::process::exit(1);
    });
    llama.set_load_time(load_time);
    // its output is the router's log
    llama.log_loads();
    if let Some(dir) = slot_dir {
        llama.keep_slots_in(dir.into());
    }
    if let Some(file) = presets {
        llama.read_presets_from(file.into());
    }
    println!("fake llama-server on {}", llama.url());
    let _ = tokio::signal::ctrl_c().await;
}
