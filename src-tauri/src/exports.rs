//! Saving what the page exports.
//!
//! The page saves a conversation, an attached file kept as it was, a skill or a type's documents
//! by a link to it on the server (`<a download>`). The webview needs to know where the file goes
//! at once, before anyone could answer a dialog. So it goes to a folder of its own first. Then a
//! save dialog asks where it belongs, and the file moves there.
use nektar_server::telemetry::LOCAL;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use tauri::webview::DownloadEvent;
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

pub struct Exports {
    app: AppHandle,
    /// Numbers the folders files wait in.
    count: AtomicU64,
}

impl Exports {
    pub fn new(app: AppHandle) -> Self {
        Exports {
            app,
            count: AtomicU64::new(0),
        }
    }

    /// The webview's download hook: true lets the download go on.
    pub fn handle(&self, event: DownloadEvent<'_>) -> bool {
        match event {
            DownloadEvent::Requested { destination, .. } => match self.waiting_place(destination) {
                Ok(place) => {
                    *destination = place;
                    true
                }
                Err(e) => {
                    self.say(format!("Couldn't save the file: {e}"));
                    false
                }
            },
            DownloadEvent::Finished {
                path: Some(path),
                success: true,
                ..
            } => {
                self.ask_where(path);
                true
            }
            DownloadEvent::Finished { path, .. } => {
                if let Some(path) = path {
                    discard(&path);
                }
                self.say("Couldn't save the file.".into());
                true
            }
            _ => true,
        }
    }

    /// A new folder in the temporary one, holding the file under the name the page gave it.
    /// (The webview's proposal is in the Downloads folder, with a number added if a file
    /// there has the name already.)
    fn waiting_place(&self, proposed: &Path) -> io::Result<PathBuf> {
        let name = proposed.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        let n = self.count.fetch_add(1, Ordering::Relaxed);
        let folder = std::env::temp_dir().join(format!("nektar-export-{}-{n}", std::process::id()));
        fs::create_dir_all(&folder)?;
        Ok(folder.join(name))
    }

    /// Asks where the file goes, offering the Downloads folder, and moves it there.
    fn ask_where(&self, file: PathBuf) {
        let name = file
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let mut dialog = self
            .app
            .dialog()
            .file()
            .set_title("Export")
            .set_file_name(name);
        if let Ok(downloads) = self.app.path().download_dir() {
            dialog = dialog.set_directory(downloads);
        }
        let app = self.app.clone();
        dialog.save_file(move |chosen| {
            let moved = match chosen.map(|c| c.into_path()) {
                None => Ok(()), // cancelled
                Some(Ok(target)) => move_file(&file, &target),
                Some(Err(e)) => Err(io::Error::other(e)),
            };
            discard(&file);
            if let Err(e) = moved {
                say(&app, format!("Couldn't save the file: {e}"));
            }
        });
    }

    fn say(&self, message: String) {
        say(&self.app, message);
    }
}

fn say(app: &AppHandle, message: String) {
    tracing::warn!(target: LOCAL, "{message}");
    app.dialog()
        .message(message)
        .title("Export")
        .kind(MessageDialogKind::Error)
        .show(|_| {});
}

/// Moves a file, copying it when the two places are on different file systems (the temporary
/// folder is often in memory).
fn move_file(from: &Path, to: &Path) -> io::Result<()> {
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    fs::copy(from, to)?;
    fs::remove_file(from)
}

/// Removes a waiting file and its folder, if they are still there.
fn discard(file: &Path) {
    let _ = fs::remove_file(file);
    if let Some(folder) = file.parent() {
        let _ = fs::remove_dir(folder);
    }
}
