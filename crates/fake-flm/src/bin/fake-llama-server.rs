//! The stand-in llama.cpp router, for working on the page without a GPU:
//!
//!     cargo run -p fake-flm --bin fake-llama-server -- [--port 18080] [--load-time 2]

use std::time::Duration;

use fake_flm::FakeLlama;

const USAGE: &str = "usage: fake-llama-server [--port 18080] [--load-time SECONDS]";

#[tokio::main]
async fn main() {
    let mut port: u16 = 18080;
    let mut load_time = Duration::from_secs(2);
    let mut args = std::env::args().skip(1);
    while let Some(option) = args.next() {
        let value = args.next().unwrap_or_default();
        let parsed = match option.as_str() {
            "--port" => value.parse().map(|p| port = p).is_ok(),
            "--load-time" => value
                .parse()
                .ok()
                .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok())
                .map(|t| load_time = t)
                .is_some(),
            _ => false,
        };
        if !parsed {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    }

    let llama = FakeLlama::start(port).await.unwrap_or_else(|error| {
        eprintln!("fake-llama-server: could not listen on {port}: {error}");
        std::process::exit(1);
    });
    llama.set_load_time(load_time);
    println!("fake llama-server on {}", llama.url());
    let _ = tokio::signal::ctrl_c().await;
}
