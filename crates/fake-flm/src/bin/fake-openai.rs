//! The stand-in OpenAI-compatible API, for working on the page without an account:
//!
//!     cargo run -p fake-flm --bin fake-openai -- [--port 18090]
//!
//! Its address is `http://127.0.0.1:PORT/api/v1`, and its key `sk-fake-key`.

use fake_flm::FakeOpenAi;

const USAGE: &str = "usage: fake-openai [--port 18090]";

#[tokio::main]
async fn main() {
    let mut port: u16 = 18090;
    let mut args = std::env::args().skip(1);
    while let Some(option) = args.next() {
        let parsed = match option.as_str() {
            "--port" => args.next().and_then(|v| v.parse().ok()).map(|p| port = p),
            _ => None,
        };
        if parsed.is_none() {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    }
    let api = FakeOpenAi::start(port).await.unwrap_or_else(|error| {
        eprintln!("fake-openai: could not listen on {port}: {error}");
        std::process::exit(1);
    });
    println!("fake openai on {}", api.url());
    let _ = tokio::signal::ctrl_c().await;
}
