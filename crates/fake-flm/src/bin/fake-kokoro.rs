//! The stand-in Kokoro, for working on the page without a speech model:
//!
//!     cargo run -p fake-flm --bin fake-kokoro -- [--port 8880] [--ready-after 2] [--delay 0.5]
//!
//! It takes the options a command line in `[kokoro_server] command` would give it. It prints
//! what it was started with first, and its thread count (`OMP_NUM_THREADS`), for the tests to
//! check. `--fake-fail` makes it stop at once, with an error.

use std::time::Duration;

use fake_flm::FakeKokoro;

const USAGE: &str =
    "usage: fake-kokoro [--port 8880] [--ready-after SECONDS] [--delay SECONDS] [--fake-fail]";

#[tokio::main]
async fn main() {
    let given: Vec<String> = std::env::args().skip(1).collect();
    println!("fake kokoro: started with {}", given.join(" "));
    println!(
        "fake kokoro: OMP_NUM_THREADS={}",
        std::env::var("OMP_NUM_THREADS").unwrap_or_default()
    );
    let mut port: u16 = 8880;
    let mut ready_after = Duration::ZERO;
    let mut delay = Duration::ZERO;
    let seconds = |value: Option<String>| {
        value
            .and_then(|v| v.parse().ok())
            .and_then(|s: f64| Duration::try_from_secs_f64(s).ok())
    };
    let mut args = given.into_iter();
    while let Some(option) = args.next() {
        let parsed = match option.as_str() {
            "--port" => args.next().and_then(|v| v.parse().ok()).map(|p| port = p),
            "--ready-after" => seconds(args.next()).map(|s| ready_after = s),
            "--delay" => seconds(args.next()).map(|s| delay = s),
            "--fake-fail" => {
                eprintln!("fake kokoro: failing, as asked");
                std::process::exit(1);
            }
            _ => None,
        };
        if parsed.is_none() {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    }
    let kokoro = FakeKokoro::start_ready_after(port, ready_after)
        .await
        .unwrap_or_else(|error| {
            eprintln!("fake kokoro: could not listen on {port}: {error}");
            std::process::exit(1);
        });
    kokoro.set_delay(delay);
    println!("fake kokoro on {}", kokoro.url());
    let _ = tokio::signal::ctrl_c().await;
}
