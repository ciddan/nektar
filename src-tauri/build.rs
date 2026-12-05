fn main() {
    // The app's own commands, for the page (src/files.rs). Naming them makes Tauri check each
    // call against the capabilities, which grant them to the page's address alone (main.rs).
    let manifest = tauri_build::AppManifest::new().commands(&["take_file", "pasted_files"]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest))
        .expect("tauri-build failed");
}
