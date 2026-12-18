//! Pictures other apps give their workflows (`POST /apps/pictures`), for a run's picture slot to
//! take by id: Loom's portrait, to cut out. Each is kept in Nektar's data folder, under the app
//! that sent it, named by its SHA-256 hash, for a while after it was last sent or used (Settings
//! → Apps), then deleted. Sending the same picture again is the same id, and keeps it longer, as
//! a run that uses it does. Another app's key doesn't find it.
//!
//! The file's time of change is when it was last sent or used: a sweep now and then, and at
//! startup, deletes those older than the setting, and a run never takes one that old.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use serde_json::{Map, Value};
use sha2::Digest;

use crate::App;

/// How long a picture is kept after it was last sent or used, in minutes: by default, and the
/// least and most Settings → Apps may give.
pub const KEEP_MINUTES: u64 = 60;
pub const LEAST_KEEP_MINUTES: u64 = 5;
pub const MOST_KEEP_MINUTES: u64 = 24 * 60;
/// The largest picture an app may send, in megabytes: by default, and the least and most
/// Settings → Apps may give.
pub const PICTURE_MB: u64 = 16;
pub const LEAST_PICTURE_MB: u64 = 1;
pub const MOST_PICTURE_MB: u64 = 64;
/// How often the pictures kept too long are looked for.
const SWEEP_EVERY: Duration = Duration::from_secs(5 * 60);

/// The limits Settings → Apps gives, within their bounds; the defaults where it has none.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    pub keep: Duration,
    pub most_bytes: u64,
}

impl Limits {
    pub fn from_settings(settings: &Map<String, Value>) -> Limits {
        let number = |key: &str, default: u64, least: u64, most: u64| {
            settings
                .get(key)
                .and_then(Value::as_u64)
                .map_or(default, |n| n.clamp(least, most))
        };
        let minutes = number(
            "appPictureMinutes",
            KEEP_MINUTES,
            LEAST_KEEP_MINUTES,
            MOST_KEEP_MINUTES,
        );
        let megabytes = number(
            "appPictureMegabytes",
            PICTURE_MB,
            LEAST_PICTURE_MB,
            MOST_PICTURE_MB,
        );
        Limits {
            keep: Duration::from_secs(minutes * 60),
            most_bytes: megabytes * 1024 * 1024,
        }
    }

    /// The limits as the page's settings are now.
    pub async fn now(app: &App) -> Limits {
        let settings = app.store.run(|store| store.settings()).await;
        Limits::from_settings(&settings.unwrap_or_default())
    }
}

/// A picture an app gave: its type, and its bytes.
pub struct Given {
    pub mime: &'static str,
    pub bytes: Vec<u8>,
}

/// The pictures apps gave, in a folder of their own.
pub struct AppPictures {
    dir: PathBuf,
}

impl AppPictures {
    pub fn new(dir: PathBuf) -> AppPictures {
        AppPictures { dir }
    }

    /// Where an app's picture is kept; none for a name that isn't a hash, or an app id that
    /// couldn't be a folder's name.
    fn path(&self, app: &str, id: &str) -> Option<PathBuf> {
        let safe =
            |s: &str, ok: fn(char) -> bool| !s.is_empty() && s.len() <= 64 && s.chars().all(ok);
        (safe(app, |c| c.is_ascii_alphanumeric() || c == '-')
            && id.len() == 64
            && safe(id, |c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()))
        .then(|| self.dir.join(app).join(id))
    }

    /// Keeps a picture `app` sent, and answers its id: refused when it isn't a PNG, JPEG or WebP.
    pub async fn keep(&self, app: &str, bytes: Vec<u8>) -> Result<String, String> {
        picture_type(&bytes)?;
        let id = hex(&sha2::Sha256::digest(&bytes));
        let path = self
            .path(app, &id)
            .ok_or_else(|| "This app can't keep pictures.".to_owned())?;
        tokio::task::spawn_blocking(move || -> std::io::Result<()> {
            if let Some(folder) = path.parent() {
                std::fs::create_dir_all(folder)?;
            }
            if path.exists() {
                // the same picture: it is kept longer
                touch(&path)
            } else {
                let part = path.with_extension("part");
                std::fs::write(&part, &bytes)?;
                std::fs::rename(&part, &path)
            }
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("The picture couldn't be kept: {e}"))?;
        Ok(id)
    }

    /// The picture `app` sent as `id`, unless it was kept longer than `keep`: it is used, so
    /// it's kept longer. None when there isn't one.
    pub async fn take(&self, app: &str, id: &str, keep: Duration) -> Option<Given> {
        let path = self.path(app, id)?;
        tokio::task::spawn_blocking(move || {
            if !fresh(&path, keep) {
                return None;
            }
            let bytes = std::fs::read(&path).ok()?;
            let _ = touch(&path);
            let mime = picture_type(&bytes).ok()?;
            Some(Given { mime, bytes })
        })
        .await
        .ok()
        .flatten()
    }

    /// Deletes the pictures kept longer than `keep`, and an app's folder left empty.
    pub async fn sweep(&self, keep: Duration) {
        let dir = self.dir.clone();
        let _ = tokio::task::spawn_blocking(move || sweep_dir(&dir, keep)).await;
    }
}

/// Sweeps the pictures apps gave now and then, from the start, as long as the server runs.
pub fn watch(app: &Arc<App>) {
    let app = app.clone();
    tokio::spawn(async move {
        let mut every = tokio::time::interval(SWEEP_EVERY);
        loop {
            every.tick().await;
            let limits = Limits::now(&app).await;
            app.app_pictures.sweep(limits.keep).await;
        }
    });
}

/// A picture's type, by its bytes: a PNG, JPEG or WebP, else why not.
pub fn picture_type(bytes: &[u8]) -> Result<&'static str, String> {
    match image::guess_format(bytes) {
        Ok(image::ImageFormat::Png) => Ok("image/png"),
        Ok(image::ImageFormat::Jpeg) => Ok("image/jpeg"),
        Ok(image::ImageFormat::WebP) => Ok("image/webp"),
        _ => Err("That isn't a PNG, JPEG or WebP picture.".to_owned()),
    }
}

/// The file's extension for a picture's type, for ComfyUI.
pub fn extension(mime: &str) -> &'static str {
    match mime {
        "image/png" => "png",
        "image/webp" => "webp",
        _ => "jpg",
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Marks a file as used now.
fn touch(path: &Path) -> std::io::Result<()> {
    std::fs::File::options()
        .write(true)
        .open(path)?
        .set_modified(SystemTime::now())
}

/// Whether a file was sent or used within `keep`.
fn fresh(path: &Path, keep: Duration) -> bool {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .is_ok_and(|at| at.elapsed().unwrap_or_default() < keep)
}

fn sweep_dir(dir: &Path, keep: Duration) {
    let Ok(apps) = std::fs::read_dir(dir) else {
        return;
    };
    for folder in apps.flatten().map(|entry| entry.path()) {
        let Ok(files) = std::fs::read_dir(&folder) else {
            continue;
        };
        for file in files.flatten().map(|entry| entry.path()) {
            if !fresh(&file, keep) {
                let _ = std::fs::remove_file(&file);
            }
        }
        // only when it's empty
        let _ = std::fs::remove_dir(&folder);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The smallest PNG: its signature and a header are enough for its type.
    fn png() -> Vec<u8> {
        let mut bytes = vec![137, 80, 78, 71, 13, 10, 26, 10];
        bytes.extend_from_slice(&[0, 0, 0, 13, b'I', b'H', b'D', b'R']);
        bytes.extend_from_slice(&[0; 17]);
        bytes
    }

    fn limits(settings: Value) -> Limits {
        Limits::from_settings(settings.as_object().unwrap())
    }

    #[test]
    fn the_limits_are_settings_within_bounds() {
        let default = limits(json!({}));
        assert_eq!(default.keep, Duration::from_secs(60 * 60));
        assert_eq!(default.most_bytes, 16 * 1024 * 1024);
        let set = limits(json!({"appPictureMinutes": 1, "appPictureMegabytes": 1000}));
        assert_eq!(set.keep, Duration::from_secs(5 * 60));
        assert_eq!(set.most_bytes, 64 * 1024 * 1024);
        assert_eq!(limits(json!({"appPictureMinutes": "soon"})), default);
    }

    #[tokio::test]
    async fn a_picture_is_kept_by_its_hash_for_its_app_alone_until_it_s_kept_too_long() {
        let dir = tempfile::tempdir().unwrap();
        let pictures = AppPictures::new(dir.path().to_path_buf());
        let id = pictures.keep("1-2", png()).await.unwrap();
        assert_eq!(id, hex(&sha2::Sha256::digest(png())));
        // the same picture again is the same id
        assert_eq!(pictures.keep("1-2", png()).await.unwrap(), id);
        let hour = Duration::from_secs(3600);
        let given = pictures.take("1-2", &id, hour).await.unwrap();
        assert_eq!((given.mime, given.bytes), ("image/png", png()));
        assert!(pictures.take("3-4", &id, hour).await.is_none());
        assert!(pictures.take("1-2", "../1-2", hour).await.is_none());

        // kept longer than a moment: gone for a run, and swept
        std::thread::sleep(Duration::from_millis(20));
        let moment = Duration::from_millis(10);
        assert!(pictures.take("1-2", &id, moment).await.is_none());
        pictures.sweep(moment).await;
        assert!(!dir.path().join("1-2").exists());
    }

    #[tokio::test]
    async fn what_isn_t_a_picture_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let pictures = AppPictures::new(dir.path().to_path_buf());
        let refused = pictures.keep("1-2", b"GIF89a....".to_vec()).await;
        assert_eq!(
            refused.unwrap_err(),
            "That isn't a PNG, JPEG or WebP picture."
        );
    }
}
