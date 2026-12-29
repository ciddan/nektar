//! Opening a store: its folders, and the migrations that bring its database up to date.

use std::fs;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;

use super::writing::{Db, Line, Writing};
use super::{Result, Store};
use crate::turns::finish::Finish;

/// The migrations, in migrations/, each taking the store from one version to the next: the
/// first makes version 1 of an empty database. SQLite's `user_version` holds the version a store
/// is at, and opening it runs the ones it hasn't had, in one transaction. A migration, once
/// released, is never changed: a new one follows it.
const MIGRATIONS: [&str; 26] = [
    include_str!("../../migrations/001_initial.sql"),
    include_str!("../../migrations/002_skills.sql"),
    include_str!("../../migrations/003_tree.sql"),
    include_str!("../../migrations/004_drafts.sql"),
    include_str!("../../migrations/005_skill_files.sql"),
    include_str!("../../migrations/006_unread.sql"),
    include_str!("../../migrations/007_queue.sql"),
    include_str!("../../migrations/008_queued_edits.sql"),
    include_str!("../../migrations/009_reasoning.sql"),
    include_str!("../../migrations/010_projects.sql"),
    include_str!("../../migrations/011_nested_projects.sql"),
    include_str!("../../migrations/012_documents.sql"),
    include_str!("../../migrations/013_proposals.sql"),
    include_str!("../../migrations/014_bin.sql"),
    include_str!("../../migrations/015_aliases.sql"),
    include_str!("../../migrations/016_suggestions.sql"),
    include_str!("../../migrations/017_apps.sql"),
    include_str!("../../migrations/018_speak.sql"),
    include_str!("../../migrations/019_steer.sql"),
    include_str!("../../migrations/020_pods.sql"),
    include_str!("../../migrations/021_trainings.sql"),
    include_str!("../../migrations/022_training_asks.sql"),
    include_str!("../../migrations/023_training_files.sql"),
    include_str!("../../migrations/024_comfy_loras.sql"),
    include_str!("../../migrations/025_training_first_step.sql"),
    include_str!("../../migrations/026_memories.sql"),
];

const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

impl Store {
    pub fn open(dir: &Path) -> Result<Self> {
        let attachments = dir.join("attachments");
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&attachments)?;
        clear_temporary_files(&attachments);
        let previews = dir.join("previews");
        builder.create(&previews)?;
        let thumbnails = previews.join("thumbnails");
        builder.create(&thumbnails)?;
        let builtin_files = dir.join("builtin-skills");
        builder.create(&builtin_files)?;
        // by hash, so one there is the one compiled in
        for builtin in super::builtin_skills::builtins() {
            for (hash, bytes) in &builtin.files {
                let path = builtin_files.join(hash);
                if !path.is_file() {
                    fs::write(&path, bytes)?;
                }
            }
        }
        let mut store = Self {
            database: dir.join("nektar.db"),
            line: Line::default(),
            _open: None,
            attachments,
            builtin_files,
            builtin_skills: true,
            previews,
            thumbnails,
        };
        let mut db = store.connect()?;
        store.back_up_before_migrating(&db)?;
        let tx = db.write()?;
        let version = tx.schema_version()?;
        match version {
            0..SCHEMA_VERSION => {
                let done = usize::try_from(version).unwrap_or_default();
                for migration in MIGRATIONS.iter().skip(done) {
                    tx.execute_batch(migration)?;
                }
                tx.set_schema_version(SCHEMA_VERSION)?;
            }
            SCHEMA_VERSION => {}
            _ => return Err(io::Error::other(format!(
                "database schema version {version} is newer than supported version {SCHEMA_VERSION}"
            ))
            .into()),
        }
        tx.commit()?;
        // Do this outside the migration transaction. A second opener can encounter a reader
        // of the old journal mode, so let SQLite wait for it.
        db.write_to_a_log()?;
        warn_of_unreadable_messages(&db);
        // a reply being written when the server stopped won't be finished. One whose body isn't
        // JSON is passed over: reading it in SQL is an error, which would end the opening.
        db.execute(
            "UPDATE messages SET body = json_set(body, '$.finish', ?1)
             WHERE role = 'assistant'
                 AND CASE WHEN json_valid(body) THEN json_extract(body, '$.finish') END = ?2",
            [Finish::Incomplete.word(), Finish::Running.word()],
        )?;
        // nor a picture ComfyUI was making for one in the background
        if let Err(error) = in_a_turn(&mut db, Self::fail_background_pictures) {
            tracing::warn!("could not mark pictures made at the last stop failed: {error}");
        }
        // nor a queued message sent without the user there to see it go
        if let Err(error) = in_a_turn(&mut db, Self::hold_all_queued) {
            tracing::warn!("could not hold the queued messages: {error}");
        }
        if let Err(error) = in_a_turn(&mut db, Self::drop_old_drafts) {
            tracing::warn!("could not drop old drafts: {error}");
        }
        if let Err(error) = store.queue_abandoned_files(&mut db) {
            tracing::warn!("could not look for abandoned attachments: {error}");
        }
        store.remove_files(&mut db);
        store._open = Some(Arc::new(Mutex::new(db)));
        Ok(store)
    }

    /// Before a store that has data is migrated, a copy of it as it was, beside it: `nektar.db.v2`
    /// before version 2 becomes 3. Made once; a later start leaves it. A copy another server
    /// made meanwhile will do. Without a copy, the store isn't migrated.
    fn back_up_before_migrating(&self, db: &Db) -> Result<()> {
        let version = db.schema_version()?;
        if version == 0 || version >= SCHEMA_VERSION {
            return Ok(());
        }
        let backup = self.database.with_extension(format!("db.v{version}"));
        if backup.exists() {
            return Ok(());
        }
        let path = backup
            .to_str()
            .ok_or_else(|| io::Error::other("the data folder's path isn't UTF-8"))?;
        match db.execute("VACUUM INTO ?1", [path]) {
            Err(_) if backup.exists() => Ok(()),
            result => Ok(result.map(drop)?),
        }
    }
}

/// Does what `write` does, whole or not at all.
fn in_a_turn(db: &mut Db, write: impl FnOnce(&Writing<'_>) -> Result<()>) -> Result<()> {
    let tx = db.write()?;
    write(&tx)?;
    tx.commit()?;
    Ok(())
}

/// Says in the log which messages can't be read, as their body isn't JSON (cut short, say): each
/// keeps its chat from opening, and nothing else says which it is.
fn warn_of_unreadable_messages(db: &Db) {
    let unreadable = || -> Result<Vec<(String, String)>> {
        let mut stmt =
            db.prepare("SELECT conversation_id, id FROM messages WHERE NOT json_valid(body)")?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    };
    match unreadable() {
        Ok(messages) => {
            for (conversation, id) in messages {
                tracing::warn!(
                    "message {id} in conversation {conversation} can't be read: what is kept \
                     of it isn't JSON. Its chat doesn't open until it is put right or removed."
                );
            }
        }
        Err(error) => tracing::warn!("could not look for messages that can't be read: {error}"),
    }
}

/// past the longest a download may take (`download.rs`).
const STRAY_AFTER: Duration = Duration::from_secs(60 * 60);

/// Removes the temporary files a server stopped (killed, or the power gone) while writing left
/// in the attachments folder `dir`: an upload's or a download's, before it was kept by its
/// hash. Their names are tempfile's, `.tmp` and six letters; a file kept is named by its hash.
/// Only those not written to for [`STRAY_AFTER`] go, as another server may share the folder and
/// be writing one; and what can't be read or removed (gone already, say) is left, as it's no
/// reason not to open the store.
fn clear_temporary_files(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if !entry.file_name().to_string_lossy().starts_with(".tmp") {
            continue;
        }
        let stray = entry.metadata().is_ok_and(|meta| {
            meta.is_file()
                && meta
                    .modified()
                    .ok()
                    .and_then(|at| at.elapsed().ok())
                    .is_some_and(|age| age > STRAY_AFTER)
        });
        if stray {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use rusqlite::Connection;

    use super::super::skills::Skill;
    use super::*;

    #[test]
    fn opens_a_versioned_store_and_refuses_a_newer_database() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let db = store.connect().unwrap();
        assert_eq!(db.schema_version().unwrap(), SCHEMA_VERSION);
        assert!(
            db.query_row("PRAGMA foreign_keys", [], |r| r.get::<_, bool>(0))
                .unwrap()
        );
        let raw = Connection::open(dir.path().join("nektar.db")).unwrap();
        assert_eq!(
            raw.pragma_query_value(None, "journal_mode", |r| r.get::<_, String>(0))
                .unwrap(),
            "wal"
        );
        raw.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
            .unwrap();
        assert!(
            Store::open(dir.path())
                .err()
                .unwrap()
                .to_string()
                .contains("newer than supported")
        );
        assert_eq!(db.schema_version().unwrap(), SCHEMA_VERSION + 1);
    }

    #[test]
    fn a_version_1_store_gains_the_skills_table_and_keeps_its_prompts() {
        let dir = tempfile::tempdir().unwrap();
        {
            let db = Connection::open(dir.path().join("nektar.db")).unwrap();
            db.execute_batch(MIGRATIONS[0]).unwrap();
            db.execute(
                "INSERT INTO prompts (id, name, text, updated) VALUES ('p', 'Short', 'Be brief.', 1)",
                [],
            )
            .unwrap();
            db.pragma_update(None, "user_version", 1).unwrap();
        }
        let store = Store::open(dir.path()).unwrap();
        assert_eq!(store.prompts().unwrap()[0].text, "Be brief.");
        assert!(
            dir.path().join("nektar.db.v1").exists(),
            "a copy from before"
        );
        store
            .save_skill(Skill {
                id: "s".into(),
                name: "Technical writing".into(),
                description: "documentation".into(),
                text: "Write plainly.".into(),
                updated: 2,
                files: Vec::new(),
                document_type: None,
                manual: false,
            })
            .unwrap();
        assert_eq!(store.skills().unwrap()[0].name, "Technical writing");
        let db = store.connect().unwrap();
        assert_eq!(db.schema_version().unwrap(), SCHEMA_VERSION);
        // opened again, it is as it was
        drop(Store::open(dir.path()).unwrap());
        assert_eq!(store.skills().unwrap().len(), 1);
    }

    #[test]
    fn a_version_2_store_becomes_a_tree_and_keeps_a_copy_of_itself() {
        let dir = tempfile::tempdir().unwrap();
        let hash = "a".repeat(64);
        {
            let db = Connection::open(dir.path().join("nektar.db")).unwrap();
            db.execute_batch(MIGRATIONS[0]).unwrap();
            db.execute_batch(MIGRATIONS[1]).unwrap();
            db.execute_batch(&format!(
                "INSERT INTO conversations VALUES ('chat', 'Chat', 1000, 1000, NULL);
                 INSERT INTO conversations VALUES ('empty', 'Empty', 1000, 1000, NULL);
                 INSERT INTO messages VALUES ('chat', 0, 'user', 'Look', '{{\"images\":[\"{hash}\"]}}');
                 INSERT INTO messages VALUES ('chat', 1, 'assistant', 'A bird', '{{}}');
                 INSERT INTO messages VALUES ('chat', 2, 'user', 'Which?', '{{\"summary\":\"Before\"}}');
                 INSERT INTO attachments VALUES ('{hash}', 'image/jpeg', 4);
                 INSERT INTO message_attachments VALUES ('chat', 0, '{hash}');"
            ))
            .unwrap();
            fs::create_dir_all(dir.path().join("attachments")).unwrap();
            fs::write(dir.path().join("attachments").join(&hash), b"bird").unwrap();
            db.pragma_update(None, "user_version", 2).unwrap();
        }

        let store = Store::open(dir.path()).unwrap();
        let (chat, messages) = store.conversation("chat").unwrap();
        assert_eq!(chat.leaf.as_deref(), Some("m2"));
        let tree: Vec<_> = messages
            .iter()
            .map(|m| (m.id.as_str(), m.parent.as_deref(), m.content.as_str()))
            .collect();
        assert_eq!(
            tree,
            [
                ("m0", None, "Look"),
                ("m1", Some("m0"), "A bird"),
                ("m2", Some("m1"), "Which?")
            ]
        );
        assert_eq!(messages[2].body["summary"], "Before");
        assert_eq!(store.conversation("empty").unwrap().0.leaf, None);
        // the picture is still named by its message
        let reopened = Store::open(dir.path()).unwrap();
        assert_eq!(reopened.attachment(&hash).unwrap().1, b"bird");

        // the copy is the database as it was, and a later start leaves it
        let copy = dir.path().join("nektar.db.v2");
        let old = Connection::open(&copy).unwrap();
        let version: i64 = old
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(version, 2);
        let count: i64 = old
            .query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 3);
        drop(old);
        assert!(copy.exists());
        let fresh = tempfile::tempdir().unwrap();
        Store::open(fresh.path()).unwrap();
        assert!(
            !fresh.path().join("nektar.db.v2").exists(),
            "a new store has nothing to copy"
        );
    }

    #[test]
    fn a_version_9_store_keeps_its_chats_out_of_any_project() {
        let dir = tempfile::tempdir().unwrap();
        {
            let db = Connection::open(dir.path().join("nektar.db")).unwrap();
            for migration in &MIGRATIONS[..9] {
                db.execute_batch(migration).unwrap();
            }
            db.execute(
                "INSERT INTO conversations (id, title, created, updated) VALUES ('c', 'Chat', 1, 1)",
                [],
            )
            .unwrap();
            db.pragma_update(None, "user_version", 9).unwrap();
        }
        let store = Store::open(dir.path()).unwrap();
        let listed = store.conversations(None).unwrap();
        assert_eq!(listed[0].title, "Chat");
        assert_eq!(listed[0].project_id, None);
        assert!(store.projects().unwrap().is_empty());
        store.save_project("p", "Garden", None).unwrap();
        store.move_conversation("c", Some("p")).unwrap();
        assert_eq!(store.projects().unwrap()[0].count, 1);
    }

    #[test]
    fn a_version_10_store_keeps_its_projects_at_the_top_with_their_chats() {
        let dir = tempfile::tempdir().unwrap();
        {
            let db = Connection::open(dir.path().join("nektar.db")).unwrap();
            for migration in &MIGRATIONS[..10] {
                db.execute_batch(migration).unwrap();
            }
            db.execute_batch(
                "INSERT INTO projects (id, name, position, created) VALUES
                     ('a', 'Garden', 0, 1), ('b', 'Thesis', 1, 2);
                 INSERT INTO conversations (id, title, created, updated, project_id)
                     VALUES ('c', 'Soil pH', 1, 1, 'b'), ('d', 'Loose', 1, 1, NULL);",
            )
            .unwrap();
            db.pragma_update(None, "user_version", 10).unwrap();
        }
        let store = Store::open(dir.path()).unwrap();
        let projects = store.projects().unwrap();
        let shown: Vec<_> = projects
            .iter()
            .map(|p| (p.name.as_str(), p.parent_id.as_deref(), p.count))
            .collect();
        assert_eq!(shown, [("Garden", None, 0), ("Thesis", None, 1)]);
        let (chat, _) = store.conversation("c").unwrap();
        assert_eq!(chat.project_id.as_deref(), Some("b"));
        assert_eq!(store.conversation("d").unwrap().0.project_id, None);
        // and they can be nested now
        store.move_project("b", Some("a")).unwrap();
        let projects = store.projects().unwrap();
        let thesis = projects.iter().find(|p| p.id == "b").unwrap();
        assert_eq!(thesis.parent_id.as_deref(), Some("a"));
    }

    #[test]
    fn opening_the_store_clears_the_temporary_files_a_stopped_server_left() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let hash = store.upload("text/plain", b"kept").unwrap();
        // tempfile's names, in the folder files are kept in: one a download cut off by a kill
        // hours ago, one another server sharing the folder is writing now
        let temporary = || {
            let file = tempfile::NamedTempFile::new_in(store.incoming()).unwrap();
            file.keep().unwrap().1
        };
        let (stray, writing) = (temporary(), temporary());
        let hours_ago = SystemTime::now() - Duration::from_secs(3 * 60 * 60);
        fs::File::options()
            .write(true)
            .open(&stray)
            .unwrap()
            .set_modified(hours_ago)
            .unwrap();
        drop(store);
        let store = Store::open(dir.path()).unwrap();
        assert!(!stray.exists());
        assert!(writing.is_file(), "a file being written is left alone");
        assert_eq!(store.attachment(&hash).unwrap().1, b"kept");
    }

    #[cfg(unix)]
    #[test]
    fn a_temporary_file_that_can_t_be_removed_doesn_t_stop_the_store_opening() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let attachments = dir.path().join("attachments");
        fs::create_dir_all(&attachments).unwrap();
        let stray = attachments.join(".tmpAbC123");
        fs::write(&stray, b"half").unwrap();
        let hours_ago = SystemTime::now() - Duration::from_secs(3 * 60 * 60);
        fs::File::options()
            .write(true)
            .open(&stray)
            .unwrap()
            .set_modified(hours_ago)
            .unwrap();
        // its folder read-only: removing it fails, as it would had it gone already
        fs::set_permissions(&attachments, fs::Permissions::from_mode(0o500)).unwrap();
        let opened = Store::open(dir.path());
        fs::set_permissions(&attachments, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(opened.is_ok(), "{:?}", opened.err());
        assert!(stray.exists());
    }
}
