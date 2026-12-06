//! Nektar's desktop app. It starts nektar's server in this process, on 127.0.0.1, then opens a
//! window on the server's page, so the page and its API share one origin as they do in a
//! browser.
//!
//! The server reads its settings from the same environment variables as `nektar-server`
//! (`NEKTAR_PORT`, `NEKTAR_BACKEND`, `NEKTAR_FLM_BIN` and the others, see its `--help`).

mod exports;
mod files;

use std::io;
use std::sync::Mutex;

use nektar_server::{Config, Running};
use tauri::ipc::CapabilityBuilder;
use tauri::webview::NewWindowResponse;
use tauri::{
    AppHandle, DragDropEvent, Manager, RunEvent, Url, WebviewUrl, WebviewWindowBuilder, WindowEvent,
};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
use tauri_plugin_opener::OpenerExt;

/// The main window's label.
const MAIN: &str = "main";

/// As in tauri.conf.json.
const IDENTIFIER: &str = "io.github.ciddan.nektar";

/// The server, kept until the app quits.
struct Server(Mutex<Option<Running>>);

fn main() {
    // The app starts flm serve when it isn't running, and llama.cpp's llama-server (as the
    // user's settings say), and stops them on exit if it started them.
    let config = Config::from_env().map(|config| Config {
        start_flm: true,
        start_llama: true,
        ..config
    });
    // One app for each port: a second launch on the same one brings this window forward and
    // goes, before it starts anything. (On another port, it's a separate app.)
    let instance = format!("{IDENTIFIER}.Port{}", config.as_ref().map_or(0, |c| c.port));

    let app = tauri::Builder::default()
        .plugin(
            tauri_plugin_single_instance::Builder::new()
                .dbus_id(instance)
                .callback(|app, _args, _cwd| bring_forward(app))
                .build(),
        )
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .plugin(tauri_plugin_dialog::init())
        // Its script for links would send them through Tauri's IPC, which the page (on the
        // server's address) has no access to; the window's new-window handler opens them.
        .plugin(
            tauri_plugin_opener::Builder::new()
                .open_js_links_on_click(false)
                .build(),
        )
        .manage(files::Offered::default())
        .invoke_handler(tauri::generate_handler![
            files::take_file,
            files::pasted_files
        ])
        .setup(|app| {
            match start_server(config) {
                Ok(server) => {
                    open_window(app.handle(), &server)?;
                    app.manage(Server(Mutex::new(Some(server))));
                    quit_when_asked(app.handle());
                }
                Err(message) => cannot_start(app.handle(), message),
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Nektar couldn't start");

    app.run(|app, event| {
        if let RunEvent::Exit = event {
            // Stop a model download cleanly, so flm leaves no half-written files behind; and stop
            // flm serve, if the app started it.
            let server = app
                .try_state::<Server>()
                .and_then(|s| s.0.lock().unwrap().take());
            if let Some(server) = server {
                tauri::async_runtime::block_on(server.shutdown());
            }
        }
    });
}

/// Quits as the window's close button does, on SIGTERM (as when the user logs out) or SIGINT, so
/// the server stops what it started.
fn quit_when_asked(app: &AppHandle) {
    use tokio::signal::unix::{SignalKind, signal};
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let (Ok(mut terminate), Ok(mut interrupt)) = (
            signal(SignalKind::terminate()),
            signal(SignalKind::interrupt()),
        ) else {
            return;
        };
        tokio::select! {
            _ = terminate.recv() => {}
            _ = interrupt.recv() => {}
        }
        app.exit(0);
    });
}

/// Binds the port and starts answering, or says why it can't.
fn start_server(config: Result<Config, String>) -> Result<Running, String> {
    let config = config?;
    let port = config.port;
    tauri::async_runtime::block_on(nektar_server::start(config)).map_err(|e| match e.kind() {
        io::ErrorKind::AddrInUse => format!(
            "Port {port} is taken by another program, so Nektar's server can't answer there.\n\n\
             To use another port, start Nektar with NEKTAR_PORT set to it."
        ),
        _ => format!("Nektar's server couldn't start: {e}"),
    })
}

/// Says why the app can't start, and quits once that's read.
fn cannot_start(app: &AppHandle, message: String) {
    eprintln!("nektar: {message}");
    let quit = app.clone();
    app.dialog()
        .message(message)
        .title("Nektar can't start")
        .kind(MessageDialogKind::Error)
        .show(move |_| quit.exit(1));
}

fn open_window(app: &AppHandle, server: &Running) -> tauri::Result<()> {
    let own: Url = server.url().parse().expect("the server's address is a URL");
    let page = page_url(app).unwrap_or_else(|| own.clone());
    let origins = [own.origin(), page.origin()];

    // The page, from its address only, may take the files the user drops on the window or
    // pastes (files.rs). Nothing else in Tauri's IPC is open to it.
    let mut capability = CapabilityBuilder::new("page")
        .window(MAIN)
        .local(false)
        .permission("allow-take-file")
        .permission("allow-pasted-files");
    for origin in &origins {
        capability = capability.remote(format!("{}/*", origin.ascii_serialization()));
    }
    app.add_capability(capability)?;

    let opener = app.clone();
    let exports = exports::Exports::new(app.clone());
    let window = WebviewWindowBuilder::new(app, MAIN, WebviewUrl::External(page))
        .title("Nektar")
        .inner_size(1100.0, 800.0)
        .min_inner_size(400.0, 480.0)
        // The page, its downloads (blob:) and the reply preview's frame (about:srcdoc) stay
        // inside. Nothing else replaces them: the page itself never leaves.
        .on_navigation(move |url| {
            matches!(url.scheme(), "about" | "blob" | "data") || origins.contains(&url.origin())
        })
        // Links in replies open in a new tab, which here is the system browser.
        .on_new_window(move |url, _features| {
            open_outside(&opener, &url);
            NewWindowResponse::Deny
        })
        .on_download(move |_webview, event| exports.handle(event))
        .build()?;

    // Files dropped from another app. (WebKitGTK would give the page only their addresses;
    // text dragged within the page still goes to the page.)
    let target = window.clone();
    window.on_window_event(move |event| {
        if let WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) = event {
            files::dropped(&target, &target.state::<files::Offered>(), paths.clone());
        }
    });
    Ok(())
}

/// With `pnpm app` (a development build, and NEKTAR_DEV_PAGE=1), the page from Vite's server,
/// so edits show at once. Vite passes the API calls on to this app's server, on port 8790.
fn page_url(app: &AppHandle) -> Option<Url> {
    let wanted = tauri::is_dev() && std::env::var_os("NEKTAR_DEV_PAGE").is_some_and(|v| v == "1");
    wanted.then(|| app.config().build.dev_url.clone()).flatten()
}

/// Opens a web or mail link with the system's own app for it.
fn open_outside(app: &AppHandle, url: &Url) {
    if !matches!(url.scheme(), "http" | "https" | "mailto") {
        return;
    }
    if let Err(e) = app.opener().open_url(url.as_str(), None::<&str>) {
        eprintln!("nektar: couldn't open {url}: {e}");
    }
}

fn bring_forward(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN) {
        // Each can fail only with the window gone.
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}
