//! Files the user hands the page from another app: dropped from the file manager, or copied
//! there and pasted.
//!
//! WebKitGTK gives the page only such files' addresses (`text/uri-list`), never the files. So
//! the app takes them instead: the window's own drop handler sees the dropped paths, and on a
//! paste the page asks the app for the clipboard's. Either way the app offers the page the
//! files by number, and the page takes each one's contents through Tauri's IPC. The page can
//! read no other file.
//!
//! WebView2, on Windows, gives the page the files themselves, as a browser does, so none of this
//! is used there.
use crate::server::telemetry::LOCAL;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use parking_lot::Mutex;
use serde::Serialize;
#[cfg(target_os = "linux")]
use tauri::State;
use tauri::ipc::Response;
use tauri::{AppHandle, Manager, WebviewWindow};

/// The largest file the page can take. A chat request can't be larger anyway.
const MAX_BYTES: u64 = 64 * 1024 * 1024;

/// The files offered to the page and not taken yet, by number.
#[derive(Default)]
pub struct Offered {
    files: Mutex<HashMap<u64, PathBuf>>,
    next: Mutex<u64>,
}

/// A file as the page sees it, before it takes it.
#[derive(Serialize, Debug, PartialEq)]
pub struct OfferedFile {
    id: u64,
    name: String,
    /// a picture's MIME type, which the page goes by; '' for anything else (a document goes by
    /// its name)
    #[serde(rename = "type")]
    mime: &'static str,
}

impl Offered {
    /// Offers the files among `paths` (not folders, and nothing that isn't there), in place of
    /// any offered earlier.
    pub fn offer(&self, paths: impl IntoIterator<Item = PathBuf>) -> Vec<OfferedFile> {
        let mut files = self.files.lock();
        let mut next = self.next.lock();
        files.clear();
        let mut offered = Vec::new();
        for path in paths {
            if !path.is_file() {
                continue;
            }
            *next += 1;
            offered.push(OfferedFile {
                id: *next,
                name: path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                mime: picture_type(&path),
            });
            files.insert(*next, path);
        }
        offered
    }

    /// An offered file's contents. Each can be taken once.
    pub fn take(&self, id: u64) -> Result<Vec<u8>, String> {
        let path = self.files.lock().remove(&id).ok_or("no such file")?;
        let name = path.display();
        let size = fs::metadata(&path)
            .map_err(|e| format!("{name}: {e}"))?
            .len();
        if size > MAX_BYTES {
            return Err(format!(
                "{name} is larger than {} MB",
                MAX_BYTES / 1024 / 1024
            ));
        }
        fs::read(&path).map_err(|e| format!("{name}: {e}"))
    }
}

/// Files dropped on the window: offered to the page, which hears of them in a `nektar:files`
/// event.
pub fn dropped(window: &WebviewWindow, offered: &Offered, paths: Vec<PathBuf>) {
    let files = offered.offer(paths);
    if files.is_empty() {
        return;
    }
    let detail = serde_json::to_string(&files).expect("offered files are JSON");
    let script = format!("dispatchEvent(new CustomEvent('nektar:files', {{ detail: {detail} }}))");
    if let Err(e) = window.eval(script) {
        tracing::warn!(target: LOCAL, "couldn't hand the dropped files to the page: {e}");
    }
}

/// The page takes an offered file's contents: read apart from the main thread, which a command
/// that isn't async runs on and the window waits for.
#[tauri::command]
pub async fn take_file(id: u64, app: AppHandle) -> Result<Response, String> {
    let read = move || app.state::<Offered>().take(id);
    let contents = tauri::async_runtime::spawn_blocking(read).await;
    contents.map_err(|e| e.to_string())?.map(Response::new)
}

/// The page found files' addresses on the clipboard as the user pasted: the files are offered.
#[cfg(target_os = "linux")]
#[tauri::command]
pub async fn pasted_files(
    app: AppHandle,
    offered: State<'_, Offered>,
) -> Result<Vec<OfferedFile>, String> {
    let (tell, uris) = tokio::sync::oneshot::channel();
    // GTK's clipboard belongs to the main thread.
    app.run_on_main_thread(move || {
        let clipboard = gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD);
        clipboard.request_uris(move |_, uris| {
            let _ = tell.send(uris.iter().map(|u| u.to_string()).collect::<Vec<_>>());
        });
    })
    .map_err(|e| e.to_string())?;
    let uris = uris.await.map_err(|e| e.to_string())?;
    let paths = uris
        .iter()
        .filter_map(|uri| gtk::glib::filename_from_uri(uri).ok())
        .map(|(path, _host)| path);
    Ok(offered.offer(paths))
}

/// Elsewhere the page has the pasted files already, and there are none to offer.
#[cfg(not(target_os = "linux"))]
#[tauri::command]
pub fn pasted_files() -> Vec<OfferedFile> {
    Vec::new()
}

/// The MIME type of a picture the page can read, by its name.
fn picture_type(path: &Path) -> &'static str {
    let extension = path.extension().map(|e| e.to_string_lossy().to_lowercase());
    match extension.as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("bmp") => "image/bmp",
        Some("avif") => "image/avif",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nektar-files-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn offers_files_only_and_each_once() {
        let dir = folder().join("once");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("Dot.PNG"), b"png").unwrap();
        fs::write(dir.join("notes.md"), b"# notes").unwrap();
        let offered = Offered::default();

        let files = offered.offer([
            dir.join("Dot.PNG"),
            dir.join("notes.md"),
            dir.clone(),         // a folder
            dir.join("missing"), // nothing there
        ]);
        assert_eq!(
            files,
            [
                OfferedFile {
                    id: 1,
                    name: "Dot.PNG".into(),
                    mime: "image/png"
                },
                OfferedFile {
                    id: 2,
                    name: "notes.md".into(),
                    mime: ""
                },
            ]
        );
        assert_eq!(offered.take(2).unwrap(), b"# notes");
        assert_eq!(offered.take(2).unwrap_err(), "no such file");
        assert_eq!(offered.take(99).unwrap_err(), "no such file");
    }

    #[test]
    fn a_new_offer_replaces_the_last() {
        let dir = folder().join("replace");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.txt"), b"a").unwrap();
        fs::write(dir.join("b.txt"), b"b").unwrap();
        let offered = Offered::default();

        offered.offer([dir.join("a.txt")]);
        let files = offered.offer([dir.join("b.txt")]);
        assert_eq!(files[0].id, 2);
        assert_eq!(offered.take(1).unwrap_err(), "no such file");
        assert_eq!(offered.take(2).unwrap(), b"b");
    }
}
