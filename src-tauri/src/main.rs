//! Nektar's desktop app. It starts nektar's server in this process, on 127.0.0.1, then opens a
//! window on the server's page, so the page and its API share one origin as they do in a
//! browser.
//!
//! The server reads its settings from the same environment variables as `nektar-server`
//! (`NEKTAR_PORT`, `NEKTAR_BACKEND`, `NEKTAR_FLM_BIN` and the others, see its `--help`).
//!
//! Or the window opens on a `nektar-server` on another machine (remote.rs), when the user names
//! one: then this computer starts no server and no runners, and the chats, models and skills
//! are that machine's. That is the only way it runs on Windows: the server needs Linux.

// no console window beside the app's own
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod exports;
mod files;
#[cfg(not(target_os = "linux"))]
#[path = "no_server.rs"]
mod server;
#[cfg(target_os = "linux")]
use nektar_server as server;
mod remote;
#[cfg(target_os = "linux")]
mod spelling;

use std::io;

use parking_lot::Mutex;
use server::telemetry::{self, LOCAL, Telemetry};
use server::{Config, Running};
use tauri::ipc::CapabilityBuilder;
use tauri::webview::NewWindowResponse;
use tauri::{
    AppHandle, DragDropEvent, Manager, RunEvent, Url, WebviewUrl, WebviewWindowBuilder, WindowEvent,
};
use tauri_plugin_dialog::{
    DialogExt, MessageDialogButtons, MessageDialogKind, MessageDialogResult,
};
use tauri_plugin_opener::OpenerExt;

/// The main window's label.
const MAIN: &str = "main";

/// As in tauri.conf.json.
const IDENTIFIER: &str = "io.github.ciddan.nektar";

/// Whether this computer can run a server of its own.
const HAS_SERVER: bool = cfg!(target_os = "linux");

/// Why it can't, when it can't.
const NO_SERVER: &str = "Nektar's own server runs on Linux only. On this computer, Nektar opens \
                         on a nektar-server on another machine.";

/// The server, kept until the app quits.
struct Server(Mutex<Option<Running>>);

/// Logging, and telemetry if the config file turns it on, until the app quits.
struct Telemetered(Mutex<Option<Telemetry>>);

fn main() {
    // The app starts flm serve when it isn't running, and llama.cpp's llama-server and Kokoro
    // (as the user's settings say), and stops them on exit if it started them. It takes a free port
    // unless NEKTAR_PORT names one.
    let config = Config::from_env_with_default_port(0).map(|config| Config {
        start_flm: true,
        start_llama: true,
        start_kokoro: true,
        ..config
    });
    // on the runtime the server will run on: telemetry's exports run there
    let config_file = config.as_ref().ok().and_then(|c| c.config_file.clone());
    let telemetry =
        tauri::async_runtime::block_on(async move { telemetry::init(config_file.as_deref()) });
    // A second launch brings the existing window forward before starting another server.
    let app = tauri::Builder::default()
        .plugin(
            tauri_plugin_single_instance::Builder::new()
                .dbus_id(IDENTIFIER)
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
        .manage(Telemetered(Mutex::new(Some(telemetry))))
        .invoke_handler(tauri::generate_handler![
            files::take_file,
            files::pasted_files,
            remote::server_setting,
            remote::switch_server
        ])
        .setup(|app| {
            let app = app.handle().clone();
            #[cfg(unix)]
            quit_when_asked(&app);
            match remote::chosen(&app) {
                Ok(None) if !HAS_SERVER => {
                    cannot_start(
                        &app,
                        format!("{NO_SERVER}\n\n{}", remote::how_to_name(&app)),
                    );
                }
                Ok(None) => tauri::async_runtime::block_on(open_local(app, config)),
                Ok(Some(server)) => {
                    tauri::async_runtime::spawn(open_remote(app, server, config));
                }
                Err(message) if !HAS_SERVER => {
                    cannot_start(&app, format!("{message}\n\n{}", remote::how_to_name(&app)));
                }
                Err(message) => offer_local(app, message, config),
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Nektar couldn't start");

    app.run(|app, event| {
        if let RunEvent::Exit = event {
            // Stop a model download cleanly, so flm leaves no half-written files behind; and stop
            // flm serve, if the app started it.
            let server = app.try_state::<Server>().and_then(|s| s.0.lock().take());
            if let Some(server) = server {
                tauri::async_runtime::block_on(server.shutdown());
            }
            // what telemetry has waiting goes, for as long as an export may take
            let telemetry = app
                .try_state::<Telemetered>()
                .and_then(|t| t.0.lock().take());
            if let Some(telemetry) = telemetry {
                tauri::async_runtime::block_on(telemetry.shutdown());
            }
        }
    });
}

/// Quits as the window's close button does, on SIGTERM (as when the user logs out) or SIGINT, so
/// the server stops what it started.
#[cfg(unix)]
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

/// Starts this computer's server and opens the window on it, or says why it can't.
async fn open_local(app: AppHandle, config: Result<Config, String>) {
    let server = match start_server(config).await {
        Ok(server) => server,
        Err(message) => return cannot_start(&app, message),
    };
    let own: Url = server.url().parse().expect("the server's address is a URL");
    let page = page_url(&app).unwrap_or_else(|| own.clone());
    let window = Window {
        origins: vec![own, page.clone()],
        page,
        title: "Nektar".to_owned(),
    };
    // Kept even if the window fails, so the server stops what it started on exit.
    app.manage(Server(Mutex::new(Some(server))));
    if let Err(e) = open_window(&app, window) {
        cannot_start(&app, format!("Nektar couldn't open its window: {e}"));
    }
}

/// Opens the window on the server elsewhere once it answers; until then, offers to try again
/// or to use this computer's own.
async fn open_remote(app: AppHandle, server: Url, local: Result<Config, String>) {
    let hostname = match remote::ask(&server).await {
        Ok(hostname) => hostname,
        Err(why) => return cannot_reach(app, server, why, local),
    };
    let name = hostname.unwrap_or_else(|| server.host_str().unwrap_or_default().to_owned());
    let window = Window {
        origins: vec![server.clone()],
        page: server,
        title: format!("Nektar \u{2014} {name}"),
    };
    if let Err(e) = open_window(&app, window) {
        cannot_start(&app, format!("Nektar couldn't open its window: {e}"));
    }
}

const RETRY: &str = "Try again";
const USE_LOCAL: &str = "Use this computer";
const QUIT: &str = "Quit";

/// The server elsewhere doesn't answer: try again, use this computer's server this time, or quit.
fn cannot_reach(app: AppHandle, server: Url, why: String, local: Result<Config, String>) {
    tracing::warn!(target: LOCAL, "{why}");
    let host = server.host_str().unwrap_or_default().to_owned();
    if !HAS_SERVER {
        let how = remote::how_to_name(&app);
        let dialog = app.dialog().clone();
        dialog
            .message(format!(
                "{why}\n\nNektar can try again. To use another server: {how}"
            ))
            .title(format!("Nektar can't reach {host}"))
            .kind(MessageDialogKind::Error)
            .buttons(MessageDialogButtons::OkCancelCustom(
                RETRY.to_owned(),
                QUIT.to_owned(),
            ))
            .show_with_result(move |choice| {
                if pressed(&choice, &MessageDialogResult::Ok, RETRY) {
                    tauri::async_runtime::spawn(open_remote(app, server, local));
                } else {
                    app.exit(0);
                }
            });
        return;
    }
    let message = format!(
        "{why}\n\nNektar can try again, or use this computer's own server and models for now."
    );
    let dialog = app.dialog().clone();
    dialog
        .message(message)
        .title(format!("Nektar can't reach {host}"))
        .kind(MessageDialogKind::Error)
        .buttons(MessageDialogButtons::YesNoCancelCustom(
            RETRY.to_owned(),
            USE_LOCAL.to_owned(),
            QUIT.to_owned(),
        ))
        .show_with_result(move |choice| {
            if pressed(&choice, &MessageDialogResult::Yes, RETRY) {
                tauri::async_runtime::spawn(open_remote(app, server, local));
            } else if pressed(&choice, &MessageDialogResult::No, USE_LOCAL) {
                tauri::async_runtime::spawn(open_local(app, local));
            } else {
                app.exit(0);
            }
        });
}

/// The setting that names a server elsewhere can't be used: use this computer's, or quit.
fn offer_local(app: AppHandle, why: String, local: Result<Config, String>) {
    tracing::warn!(target: LOCAL, "{why}");
    let dialog = app.dialog().clone();
    dialog
        .message(why)
        .title("Nektar can't use that server")
        .kind(MessageDialogKind::Error)
        .buttons(MessageDialogButtons::OkCancelCustom(
            USE_LOCAL.to_owned(),
            QUIT.to_owned(),
        ))
        .show_with_result(move |choice| {
            if pressed(&choice, &MessageDialogResult::Ok, USE_LOCAL) {
                tauri::async_runtime::spawn(open_local(app, local));
            } else {
                app.exit(0);
            }
        });
}

/// Whether the dialog's button `label` was pressed, which a platform may report as the standard
/// button it stands in for.
fn pressed(choice: &MessageDialogResult, standard: &MessageDialogResult, label: &str) -> bool {
    choice == standard || matches!(choice, MessageDialogResult::Custom(pressed) if pressed == label)
}

/// Binds the port and starts answering, or says why it can't.
async fn start_server(config: Result<Config, String>) -> Result<Running, String> {
    let config = config?;
    let port = config.port;
    server::start(config).await.map_err(|e| match e.kind() {
        io::ErrorKind::AddrInUse => format!(
            "Port {port} is taken by another program, so Nektar's server can't answer there.\n\n\
             To use another port, start Nektar with NEKTAR_PORT set to it."
        ),
        _ => format!("Nektar's server couldn't start: {e}"),
    })
}

/// Says why the app can't start, and quits once that's read.
fn cannot_start(app: &AppHandle, message: String) {
    tracing::error!(target: LOCAL, "{message}");
    let quit = app.clone();
    app.dialog()
        .message(message)
        .title("Nektar can't start")
        .kind(MessageDialogKind::Error)
        .show(move |_| quit.exit(1));
}

/// What the window shows.
struct Window {
    /// the page it opens on
    page: Url,
    /// the addresses whose origins the page may use the app's IPC from, and stay on
    origins: Vec<Url>,
    /// until the page names itself; the page's own title follows
    title: String,
}

fn open_window(app: &AppHandle, window: Window) -> tauri::Result<()> {
    let Window {
        page,
        origins,
        title,
    } = window;
    let origins: Vec<_> = origins.iter().map(Url::origin).collect();

    // The page, from its address only, may take the files the user drops on the window or
    // pastes (files.rs), and see and change which server the window opens on (remote.rs).
    // Nothing else in Tauri's IPC is open to it.
    let mut capability = CapabilityBuilder::new("page")
        .window(MAIN)
        .local(false)
        .permission("allow-take-file")
        .permission("allow-pasted-files")
        .permission("allow-server-setting")
        .permission("allow-switch-server");
    for origin in &origins {
        capability = capability.remote(format!("{}/*", origin.ascii_serialization()));
    }
    app.add_capability(capability)?;

    let opener = app.clone();
    let exports = exports::Exports::new(app.clone());
    let builder = WebviewWindowBuilder::new(app, MAIN, WebviewUrl::External(page));
    // WebView2 gives the page the files dropped on it, unless Tauri takes them first.
    #[cfg(windows)]
    let builder = builder.disable_drag_drop_handler();
    let window = builder
        .title(title)
        // The page's title says which machine it's from ("Nektar — tower"), when not this one.
        .on_document_title_changed(|window, title| {
            if !title.is_empty() {
                // It can fail only with the window gone.
                let _ = window.set_title(&title);
            }
        })
        .inner_size(1100.0, 800.0)
        .min_inner_size(400.0, 480.0)
        // The page, its downloads (from its own address) and the reply preview's frame
        // (about:srcdoc) stay inside. Nothing else replaces them: the page itself never leaves.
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

    // Windows' and macOS's webviews check spelling on their own
    #[cfg(target_os = "linux")]
    spelling::check(&window);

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
        tracing::warn!(target: LOCAL, "couldn't open {url}: {e}");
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
