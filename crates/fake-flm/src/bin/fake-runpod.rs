//! The stand-in RunPod, for working on the page without an account or a bill:
//!
//!     cargo run -p fake-flm --bin fake-runpod -- [--port 18100] [--looks 10]
//!
//! Its address is `http://127.0.0.1:PORT/v2`, its key `rpa_fake_key`, and its template
//! `fake1template`. `--looks`: how often a training is asked after before it is done.

use fake_flm::FakeRunPod;

const USAGE: &str = "usage: fake-runpod [--port 18100] [--looks 10]";

#[tokio::main]
async fn main() {
    let mut port: u16 = 18100;
    let mut looks = 10;
    let mut args = std::env::args().skip(1);
    while let Some(option) = args.next() {
        let parsed = match option.as_str() {
            "--port" => args.next().and_then(|v| v.parse().ok()).map(|p| port = p),
            "--looks" => args.next().and_then(|v| v.parse().ok()).map(|n| looks = n),
            _ => None,
        };
        if parsed.is_none() {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    }
    let runpod = FakeRunPod::start(port).await.unwrap_or_else(|error| {
        eprintln!("fake-runpod: could not listen on {port}: {error}");
        std::process::exit(1);
    });
    // both are there at once
    runpod.downloaded(26_300_000_000, true);
    runpod.train_in(looks);
    println!("fake runpod on {}", runpod.url());
    let _ = tokio::signal::ctrl_c().await;
}
