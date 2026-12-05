//! The stand-in `flm serve`, for working on the page without an NPU:
//!
//!     cargo run -p fake-flm -- [--port 52625] [--delay 0.05]

use std::time::Duration;

use fake_flm::FakeFlm;

const USAGE: &str = "usage: fake-flm [--port 52625] [--delay SECONDS]";

#[tokio::main]
async fn main() {
    let mut port: u16 = 52625;
    let mut delay = Duration::from_millis(50);
    let mut args = std::env::args().skip(1);
    while let Some(option) = args.next() {
        let value = args.next().unwrap_or_default();
        let parsed = match option.as_str() {
            "--port" => value.parse().map(|p| port = p).is_ok(),
            "--delay" => value
                .parse()
                .ok()
                .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok())
                .map(|d| delay = d)
                .is_some(),
            _ => false,
        };
        if !parsed {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    }

    let flm = FakeFlm::start(port).await.unwrap_or_else(|error| {
        eprintln!("fake-flm: could not listen on {port}: {error}");
        std::process::exit(1);
    });
    flm.set_delay(delay);
    println!("fake flm serve on {}", flm.url());
    let _ = tokio::signal::ctrl_c().await;
}
