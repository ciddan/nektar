//! The stand-in Hugging Face, for the browser tests and for working on the page offline:
//!
//!     cargo run -p fake-flm --bin fake-hf -- --root DIR [--port 0] [--break-after BYTES]
//!         [--pace BYTES_PER_SECOND]
//!
//! It serves the repositories in DIR (`DIR/owner/name/...`). With `--break-after`, each file's
//! first transfer stops after that many bytes, as a broken connection does. With `--pace`, files
//! are sent at that speed.

use std::path::PathBuf;

use fake_flm::FakeHf;

const USAGE: &str =
    "usage: fake-hf --root DIR [--port 0] [--break-after BYTES] [--pace BYTES_PER_SECOND]";

#[tokio::main]
async fn main() {
    let mut root = None;
    let mut port: u16 = 0;
    let mut break_after = None;
    let mut pace = None;
    let mut args = std::env::args().skip(1);
    while let Some(option) = args.next() {
        let parsed = match option.as_str() {
            "--root" => args.next().map(|dir| root = Some(PathBuf::from(dir))),
            "--port" => args.next().and_then(|v| v.parse().ok()).map(|p| port = p),
            "--break-after" => args
                .next()
                .and_then(|v| v.parse().ok())
                .map(|n| break_after = Some(n)),
            "--pace" => args
                .next()
                .and_then(|v| v.parse().ok())
                .map(|n| pace = Some(n)),
            _ => None,
        };
        if parsed.is_none() {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    }
    let Some(root) = root else {
        eprintln!("{USAGE}");
        std::process::exit(2);
    };
    let hf = FakeHf::start(port, root).await.unwrap_or_else(|error| {
        eprintln!("fake-hf: could not listen on {port}: {error}");
        std::process::exit(1);
    });
    if let Some(bytes) = break_after {
        hf.break_after(bytes);
    }
    if let Some(bytes_per_second) = pace {
        hf.pace(bytes_per_second);
    }
    println!("fake hf on {}", hf.url());
    let _ = tokio::signal::ctrl_c().await;
}
