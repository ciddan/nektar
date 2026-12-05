use std::path::Path;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    // Debug builds read the page from disk. Release builds also need to catch new asset names
    // when Vite rebuilds the page.
    if std::env::var("PROFILE").as_deref() != Ok("debug") {
        let dist = Path::new("../../web/dist");
        println!("cargo::rerun-if-changed={}", dist.display());
        assert!(
            dist.join("index.html").is_file(),
            "Build the page first with `pnpm --dir web install` and `pnpm --dir web build`."
        );
    }
}
