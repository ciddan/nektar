//! The files messages, drafts and skills name, kept by their hash: a file stays while
//! anything names it, and goes when nothing does.

use super::builtin_skills::builtin_file;
use std::fs;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{Error, Result, Store};
use crate::preview;

/// How long a picture may wait for a message that names it: one attached and never sent goes
/// after this, when a server next opens the store.
pub(super) const ABANDONED_AFTER: Duration = Duration::from_secs(24 * 60 * 60);

/// The file the user attached, its bytes unchanged, kept beside what the model is sent (the
/// scaled picture, the document's text) when Settings' "Running code" is on.
#[derive(Deserialize, Serialize, Clone, PartialEq, Debug)]
pub struct Original {
    pub hash: String,
    pub mime: String,
    pub size: u64,
}

/// A media type alone, `type/subtype`, without parameters.
pub fn plain_mime(mime: &str) -> bool {
    let token = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"!#$&-^_.+".contains(&c))
    };
    mime.len() <= 127
        && mime
            .split_once('/')
            .is_some_and(|(kind, sub)| token(kind) && token(sub))
}

pub fn valid_hash(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

impl Store {
    pub(super) fn queue_unused_files(db: &Connection, candidates: &[String]) -> Result<()> {
        let mut delete = db.prepare(
            "DELETE FROM attachments WHERE hash = ?1
             AND NOT EXISTS (SELECT 1 FROM message_attachments WHERE hash = ?1)
             AND NOT EXISTS (SELECT 1 FROM draft_attachments WHERE hash = ?1)
             AND NOT EXISTS (SELECT 1 FROM queued_attachments WHERE hash = ?1)
             AND NOT EXISTS (SELECT 1 FROM skill_files WHERE hash = ?1)
             AND NOT EXISTS (SELECT 1 FROM document_files WHERE hash = ?1)
             AND NOT EXISTS (SELECT 1 FROM proposal_files WHERE hash = ?1)",
        )?;
        let mut enqueue =
            db.prepare("INSERT OR IGNORE INTO attachment_deletions (hash) VALUES (?1)")?;
        for hash in candidates {
            if delete.execute([hash])? != 0 {
                enqueue.execute([hash])?;
            }
        }
        Ok(())
    }

    /// Queues the pictures no message names that were uploaded more than a day ago.
    pub(super) fn queue_abandoned_files(&self, db: &mut Connection) -> Result<()> {
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let unused: Vec<String> = tx
            .prepare(
                "SELECT hash FROM attachments AS a
                 WHERE NOT EXISTS (SELECT 1 FROM message_attachments AS m WHERE m.hash = a.hash)
                   AND NOT EXISTS (SELECT 1 FROM draft_attachments AS d WHERE d.hash = a.hash)
                   AND NOT EXISTS (SELECT 1 FROM queued_attachments AS q WHERE q.hash = a.hash)
                   AND NOT EXISTS (SELECT 1 FROM skill_files AS s WHERE s.hash = a.hash)
                   AND NOT EXISTS (SELECT 1 FROM document_files AS f WHERE f.hash = a.hash)
                   AND NOT EXISTS (SELECT 1 FROM proposal_files AS p WHERE p.hash = a.hash)",
            )?
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let abandoned: Vec<String> = unused
            .into_iter()
            .filter(|hash| {
                let age = fs::metadata(self.attachments.join(hash))
                    .and_then(|file| file.modified())
                    .ok()
                    .and_then(|modified| modified.elapsed().ok());
                // a file that's gone is abandoned too
                age.is_none_or(|age| age > ABANDONED_AFTER)
            })
            .collect();
        Self::queue_unused_files(&tx, &abandoned)?;
        tx.commit()?;
        Ok(())
    }

    pub(super) fn remove_files(&self, db: &mut Connection) {
        let mut remove = || -> Result<()> {
            // A second server may have uploaded the picture since the conversation was deleted.
            // Recheck under the same SQLite write lock as an upload.
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let unused = {
                let mut stmt = tx.prepare("SELECT hash FROM attachment_deletions")?;
                stmt.query_map([], |row| row.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?
            };
            for hash in unused {
                if valid_hash(&hash)
                    && !Self::has_attachment(&tx, &hash)?
                    && let Err(error) = fs::remove_file(self.attachments.join(&hash))
                    && error.kind() != io::ErrorKind::NotFound
                {
                    tracing::warn!("could not remove attachment {hash}: {error}");
                    continue;
                }
                // its preview and thumbnail, if it had them: made again if the picture comes back
                if valid_hash(&hash) && !Self::has_attachment(&tx, &hash)? {
                    let _ = fs::remove_file(self.previews.join(&hash));
                    let _ = fs::remove_file(self.thumbnails.join(&hash));
                }
                tx.execute("DELETE FROM attachment_deletions WHERE hash = ?1", [&hash])?;
            }
            tx.commit()?;
            Ok(())
        };
        if let Err(error) = remove() {
            tracing::warn!("could not clean up attachment files: {error}");
        }
    }

    pub(super) fn has_attachment(db: &Connection, hash: &str) -> Result<bool> {
        Ok(db.query_row(
            "SELECT EXISTS(SELECT 1 FROM attachments WHERE hash = ?1)",
            [hash],
            |row| row.get(0),
        )?)
    }

    pub fn upload(&self, mime: &str, bytes: &[u8]) -> Result<String> {
        let hash = hex::encode(Sha256::digest(bytes));
        let path = self.attachments.join(&hash);
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if path.is_file() {
            // uploaded again: it's wanted, so not abandoned
            fs::File::options()
                .write(true)
                .open(&path)?
                .set_modified(SystemTime::now())?;
        } else {
            let mut file = tempfile::NamedTempFile::new_in(&self.attachments)?;
            file.write_all(bytes)?;
            file.as_file().sync_all()?;
            file.persist(path).map_err(|error| error.error)?;
            #[cfg(unix)]
            fs::File::open(&self.attachments)?.sync_all()?;
        }
        tx.execute(
            "INSERT OR IGNORE INTO attachments (hash, mime, bytes) VALUES (?1, ?2, ?3)",
            params![hash, mime, bytes.len() as i64],
        )?;
        tx.commit()?;
        Ok(hash)
    }

    /// The folder a file is written to while it's downloaded, so it's kept by a rename
    /// ([`keep_file`](Self::keep_file)).
    pub fn incoming(&self) -> &std::path::Path {
        &self.attachments
    }

    /// Keeps a file written to a temporary file in [`incoming`](Self::incoming), whose SHA-256
    /// is `hash` and size `size`, as [`upload`](Self::upload) keeps bytes.
    pub fn keep_file(
        &self,
        mime: &str,
        file: tempfile::NamedTempFile,
        hash: &str,
        size: u64,
    ) -> Result<()> {
        if !valid_hash(hash) {
            return Err(Error::Invalid("Invalid file hash."));
        }
        let path = self.attachments.join(hash);
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if path.is_file() {
            // kept already: it's wanted, so not abandoned; the copy goes with `file`
            fs::File::options()
                .write(true)
                .open(&path)?
                .set_modified(SystemTime::now())?;
        } else {
            file.persist(path).map_err(|error| error.error)?;
            #[cfg(unix)]
            fs::File::open(&self.attachments)?.sync_all()?;
        }
        tx.execute(
            "INSERT OR IGNORE INTO attachments (hash, mime, bytes) VALUES (?1, ?2, ?3)",
            params![hash, mime, size as i64],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Where an attachment's bytes are kept, for one with a valid hash: a built-in skill's file
    /// in a folder of its own.
    pub fn attachment_path(&self, hash: &str) -> Option<PathBuf> {
        if !valid_hash(hash) {
            return None;
        }
        if builtin_file(hash).is_some() {
            return Some(self.builtin_files.join(hash));
        }
        Some(self.attachments.join(hash))
    }

    pub fn attachment(&self, hash: &str) -> Result<(String, Vec<u8>)> {
        if let Some((mime, bytes)) = builtin_file(hash) {
            return Ok((mime.to_owned(), bytes.to_vec()));
        }
        let (mime, mut file) = self.open_attachment(hash)?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        Ok((mime, bytes))
    }

    /// A stored file's type, and the file open to read: for one sent as it's read, whatever its
    /// size.
    pub fn open_attachment(&self, hash: &str) -> Result<(String, fs::File)> {
        const MISSING: Error = Error::Missing("Attachment not found.");
        let path = self.attachment_path(hash).ok_or(MISSING)?;
        let mime = match builtin_file(hash) {
            Some((mime, _)) => mime.to_owned(),
            None => self
                .connect()?
                .query_row(
                    "SELECT mime FROM attachments WHERE hash = ?1",
                    [hash],
                    |row| row.get(0),
                )
                .optional()?
                .ok_or(MISSING)?,
        };
        let file = fs::File::open(path).map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                MISSING
            } else {
                error.into()
            }
        })?;
        Ok((mime, file))
    }

    /// A stored picture's width and height in pixels, read from its header: none for a picture
    /// Nektar can't read, or one not stored.
    pub fn picture_size(&self, hash: &str) -> Option<(u32, u32)> {
        if !valid_hash(hash) {
            return None;
        }
        let file = fs::File::open(self.attachments.join(hash)).ok()?;
        preview::size(io::BufReader::new(file))
    }

    /// A picture to show at a few hundred pixels: its preview, made once and kept, or the
    /// picture itself when it is small or of a type Nektar doesn't resize ([`preview::make`]).
    pub fn preview(&self, hash: &str) -> Result<(String, Vec<u8>)> {
        if valid_hash(hash)
            && let Ok(bytes) = fs::read(self.previews.join(hash))
        {
            return Ok((preview::mime_of(&bytes).to_owned(), bytes));
        }
        let (mime, bytes) = self.attachment(hash)?;
        match preview::make(&mime, &bytes) {
            Ok(Some((mime, smaller))) => {
                // written whole, then put in place: a second request never reads half a file
                let path = self.previews.join(hash);
                let partial = path.with_extension(format!("{}.part", std::process::id()));
                if let Err(error) =
                    fs::write(&partial, &smaller).and_then(|()| fs::rename(&partial, &path))
                {
                    tracing::warn!("could not keep the preview of {hash}: {error}");
                    let _ = fs::remove_file(&partial);
                }
                Ok((mime.to_owned(), smaller))
            }
            Ok(None) => Ok((mime, bytes)),
            // a picture Nektar can't read is shown as it is, for the browser to try
            Err(error) => {
                tracing::warn!("no preview of {hash}: {error}");
                Ok((mime, bytes))
            }
        }
    }
    /// A picture to show on a tile or a row of the Files page: its thumbnail, made once and
    /// kept, made from its preview when that is kept; else the preview or the picture itself,
    /// when it is as small ([`preview::thumbnail`]).
    pub fn thumbnail(&self, hash: &str) -> Result<(String, Vec<u8>)> {
        if valid_hash(hash)
            && let Ok(bytes) = fs::read(self.thumbnails.join(hash))
        {
            return Ok((preview::mime_of(&bytes).to_owned(), bytes));
        }
        // the preview is far quicker to read than ComfyUI's picture of megabytes
        let (mime, bytes) = match fs::read(self.previews.join(hash)) {
            Ok(bytes) if valid_hash(hash) => (preview::mime_of(&bytes).to_owned(), bytes),
            _ => self.attachment(hash)?,
        };
        match preview::thumbnail(&mime, &bytes) {
            Ok(Some((mime, smaller))) => {
                // written whole, then put in place, as a preview is
                let path = self.thumbnails.join(hash);
                let partial = path.with_extension(format!("{}.part", std::process::id()));
                if let Err(error) =
                    fs::write(&partial, &smaller).and_then(|()| fs::rename(&partial, &path))
                {
                    tracing::warn!("could not keep the thumbnail of {hash}: {error}");
                    let _ = fs::remove_file(&partial);
                }
                Ok((mime.to_owned(), smaller))
            }
            Ok(None) => Ok((mime, bytes)),
            Err(error) => {
                tracing::warn!("no thumbnail of {hash}: {error}");
                Ok((mime, bytes))
            }
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use serde_json::{Value, json};

    use super::super::conversations::tests::{chat, message};
    use super::*;

    #[test]
    fn two_stores_keep_a_picture_until_its_last_reference_is_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let first = Store::open(dir.path()).unwrap();
        let second = Store::open(dir.path()).unwrap();
        let hash = first.upload("image/jpeg", b"same picture").unwrap();
        assert_eq!(second.upload("image/jpeg", b"same picture").unwrap(), hash);
        assert_eq!(fs::read_dir(&first.attachments).unwrap().count(), 1);
        for (store, id) in [(&first, "first"), (&second, "second")] {
            store.save_conversation(chat(id), true).unwrap();
            store
                .save_message(id, message("see", None, "see", &[&hash]))
                .unwrap();
        }
        assert_eq!(second.conversations(None).unwrap().len(), 2);
        first.delete_conversation("first").unwrap();
        assert_eq!(second.attachment(&hash).unwrap().1, b"same picture");
        second.delete_conversation("second").unwrap();
        assert!(matches!(first.attachment(&hash), Err(Error::Missing(_))));
        assert!(!first.attachments.join(hash).exists());
    }

    #[test]
    fn a_picture_no_message_names_goes_after_a_day() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        store.save_conversation(chat("chat"), true).unwrap();
        let sent = store.upload("image/jpeg", b"sent long ago").unwrap();
        store
            .save_message("chat", message("see", None, "see", &[&sent]))
            .unwrap();
        let abandoned = store.upload("image/jpeg", b"never sent").unwrap();
        let fresh = store.upload("image/jpeg", b"being written").unwrap();
        let long_ago = SystemTime::now() - ABANDONED_AFTER - Duration::from_secs(60);
        for hash in [&sent, &abandoned] {
            fs::File::options()
                .write(true)
                .open(store.attachments.join(hash))
                .unwrap()
                .set_modified(long_ago)
                .unwrap();
        }

        let reopened = Store::open(dir.path()).unwrap();
        assert!(matches!(
            reopened.attachment(&abandoned),
            Err(Error::Missing(_))
        ));
        assert!(!reopened.attachments.join(&abandoned).exists());
        assert_eq!(reopened.attachment(&sent).unwrap().1, b"sent long ago");
        assert_eq!(reopened.attachment(&fresh).unwrap().1, b"being written");
    }

    #[test]
    fn a_large_picture_s_preview_is_made_once_and_goes_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        // a noisy PNG, as large as a photograph: ComfyUI's are megabytes
        let mut seed = 5u32;
        let noisy = image::RgbImage::from_fn(1600, 900, |_, _| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let [a, b, c, _] = seed.to_le_bytes();
            image::Rgb([a, b, c])
        });
        let mut png = io::Cursor::new(Vec::new());
        noisy.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let hash = store.upload("image/png", png.get_ref()).unwrap();
        // its size is the picture's, not the preview's
        assert_eq!(store.picture_size(&hash), Some((1600, 900)));
        let text = store.upload("text/plain", b"not a picture").unwrap();
        assert_eq!(store.picture_size(&text), None);
        assert_eq!(store.picture_size("0123456789abcdef"), None);

        let (mime, preview) = store.preview(&hash).unwrap();
        assert_eq!(mime, "image/jpeg");
        assert!(preview.len() < png.get_ref().len() / 2);
        let kept = store.previews.join(&hash);
        assert_eq!(fs::read(&kept).unwrap(), preview);
        // the Files page's thumbnail, made from the preview and kept too
        let (mime, thumbnail) = store.thumbnail(&hash).unwrap();
        assert_eq!(mime, "image/jpeg");
        assert_eq!(preview::size(io::Cursor::new(&thumbnail)), Some((853, 480)));
        let kept_thumbnail = store.thumbnails.join(&hash);
        assert_eq!(fs::read(&kept_thumbnail).unwrap(), thumbnail);
        // the kept one is read, not made again
        fs::write(&kept, b"\xff\xd8 the kept preview").unwrap();
        assert_eq!(
            store.preview(&hash).unwrap().1,
            b"\xff\xd8 the kept preview"
        );
        // a small picture is its own, and nothing is kept for it
        let small = store.upload("image/jpeg", b"a small picture").unwrap();
        assert_eq!(
            store.preview(&small).unwrap(),
            ("image/jpeg".into(), b"a small picture".to_vec())
        );
        assert!(!store.previews.join(&small).exists());
        assert_eq!(
            store.thumbnail(&small).unwrap(),
            ("image/jpeg".into(), b"a small picture".to_vec())
        );
        assert!(!store.thumbnails.join(&small).exists());

        // no message names the picture, and a day has gone: its preview goes with it
        let long_ago = SystemTime::now() - ABANDONED_AFTER - Duration::from_secs(60);
        fs::File::options()
            .write(true)
            .open(store.attachments.join(&hash))
            .unwrap()
            .set_modified(long_ago)
            .unwrap();
        let reopened = Store::open(dir.path()).unwrap();
        assert!(!kept.exists());
        assert!(!kept_thumbnail.exists());
        assert!(matches!(reopened.preview(&hash), Err(Error::Missing(_))));
        assert!(matches!(reopened.thumbnail(&hash), Err(Error::Missing(_))));
    }

    pub(crate) fn age(store: &Store, hash: &str, by: Duration) {
        fs::File::options()
            .write(true)
            .open(store.attachments.join(hash))
            .unwrap()
            .set_modified(SystemTime::now() - by)
            .unwrap();
    }

    pub(crate) fn original(hash: &str, mime: &str) -> Option<Original> {
        Some(Original {
            hash: hash.into(),
            mime: mime.into(),
            size: 7,
        })
    }

    #[test]
    fn a_message_keeps_the_originals_of_what_was_attached_until_it_goes() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        store.save_conversation(chat("chat"), true).unwrap();
        let picture = store.upload("image/jpeg", b"a cat").unwrap();
        let photo = store.upload("image/png", b"the cat, as taken").unwrap();
        let with_files = |files: Value| {
            let mut question = message("q1", None, "Look", &[&picture]);
            question.body.insert("files".into(), files);
            question
        };

        let unknown = "0".repeat(64);
        assert!(matches!(
            store.save_message(
                "chat",
                with_files(json!([{"name": "x.png", "hash": unknown}]))
            ),
            Err(Error::Missing(_))
        ));
        assert!(matches!(
            store.save_message("chat", with_files(json!([{"name": "x.png"}]))),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            store.save_message("chat", with_files(json!("cat.png"))),
            Err(Error::Invalid(_))
        ));

        let file = json!({"name": "cat.png", "hash": photo, "mime": "image/png", "size": 17});
        store
            .save_message("chat", with_files(json!([file])))
            .unwrap();
        let (_, messages) = store.conversation("chat").unwrap();
        assert_eq!(messages[0].body["files"], json!([file]));
        age(&store, &photo, ABANDONED_AFTER + Duration::from_secs(60));
        let reopened = Store::open(dir.path()).unwrap();
        assert!(reopened.attachment(&photo).is_ok(), "the message names it");

        reopened.delete_message("chat", "q1").unwrap();
        assert!(
            !reopened.attachments.join(&photo).exists(),
            "it went with the message"
        );
    }

    #[test]
    fn opening_the_store_finishes_a_committed_attachment_cleanup() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let removed = store.upload("image/jpeg", b"removed picture").unwrap();
        let uploaded_again = store.upload("image/jpeg", b"reused picture").unwrap();
        let mut db = store.connect().unwrap();
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .unwrap();
        Store::queue_unused_files(&tx, &[removed.clone(), uploaded_again.clone()]).unwrap();
        tx.commit().unwrap();
        assert!(store.attachments.join(&removed).exists());
        store.upload("image/jpeg", b"reused picture").unwrap();

        let reopened = Store::open(dir.path()).unwrap();
        assert!(!reopened.attachments.join(removed).exists());
        assert_eq!(
            reopened.attachment(&uploaded_again).unwrap().1,
            b"reused picture"
        );
    }
}
