//! Other apps, such as Loom: each has a name and a key, which it sends to use the API from
//! elsewhere and the routes under `/apps` (guards.rs), and the skills offered to it, the only
//! ones it sees and runs there (apps.rs). See docs/apps.md.
//!
//! Nektar makes each key and shows it once. Only its SHA-256 is kept, and its last four
//! characters, to tell keys apart: a lost key is made anew, never shown again.
//!
//! Which skills an app is offered is the user's own, as a skill's shortcut is: a skill's export
//! leaves it out.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::builtin_skills::{builtins, is_builtin};
use super::{Error, Result, Store, now_ms};

/// How every key begins, to tell it from other keys.
pub const KEY_PREFIX: &str = "nk_";

/// Longest app name, in characters.
pub const APP_NAME_CHARS: usize = 64;

/// A request that brings a key marks the app used at most this often (ms).
const USE_MARKED_EVERY: i64 = 60_000;

/// An app, as the page lists it.
#[derive(Serialize, Clone, PartialEq, Debug)]
pub struct ClientApp {
    pub id: String,
    pub name: String,
    /// the last four characters of its key
    #[serde(rename = "keyHint")]
    pub key_hint: String,
    pub created: i64,
    /// when a request last brought its key (ms), to the minute; none: never
    #[serde(rename = "lastUsed")]
    pub last_used: Option<i64>,
    /// the ids of the skills offered to it
    pub skills: Vec<String>,
}

/// A new key: `nk_` and 32 random bytes, in base64url.
fn new_key() -> String {
    let bytes: [u8; 32] = rand::random();
    format!("{KEY_PREFIX}{}", URL_SAFE_NO_PAD.encode(bytes))
}

fn key_hash(key: &str) -> String {
    hex::encode(Sha256::digest(key.as_bytes()))
}

fn key_hint(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    chars[chars.len().saturating_sub(4)..].iter().collect()
}

/// An app's name, trimmed, or why it can't be one.
fn app_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > APP_NAME_CHARS {
        return Err(Error::Invalid("An app's name is 1 to 64 characters."));
    }
    Ok(name.to_owned())
}

fn name_taken(error: rusqlite::Error, name: &str) -> Error {
    match error {
        rusqlite::Error::SqliteFailure(failure, _)
            if failure.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            Error::Conflict(format!("There is an app named \"{name}\" already."))
        }
        other => other.into(),
    }
}

impl Store {
    /// Every app, by name.
    pub fn apps(&self) -> Result<Vec<ClientApp>> {
        let db = self.connect()?;
        let mut stmt = db.prepare(
            "SELECT id, name, key_hint, created, last_used FROM apps ORDER BY name COLLATE NOCASE",
        )?;
        let mut apps = stmt
            .query_map([], |row| {
                Ok(ClientApp {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    key_hint: row.get(2)?,
                    created: row.get(3)?,
                    last_used: row.get(4)?,
                    skills: Vec::new(),
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut offered =
            db.prepare("SELECT skill_id FROM skill_apps WHERE app_id = ?1 ORDER BY skill_id")?;
        for app in &mut apps {
            app.skills = offered
                .query_map([&app.id], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
        }
        Ok(apps)
    }

    /// Makes an app, and the key it alone is ever shown with.
    pub fn add_app(&self, name: &str) -> Result<(ClientApp, String)> {
        let name = app_name(name)?;
        let key = new_key();
        let app = ClientApp {
            id: format!("{}-{}", rand::random::<u32>(), rand::random::<u32>()),
            name: name.clone(),
            key_hint: key_hint(&key),
            created: now_ms(),
            last_used: None,
            skills: Vec::new(),
        };
        self.connect()?
            .execute(
                "INSERT INTO apps (id, name, key_hash, key_hint, created) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![app.id, app.name, key_hash(&key), app.key_hint, app.created],
            )
            .map_err(|e| name_taken(e, &name))?;
        Ok((app, key))
    }

    pub fn rename_app(&self, id: &str, name: &str) -> Result<()> {
        let name = app_name(name)?;
        let changed = self
            .connect()?
            .execute("UPDATE apps SET name = ?2 WHERE id = ?1", params![id, name])
            .map_err(|e| name_taken(e, &name))?;
        if changed == 0 {
            return Err(Error::Missing("App not found."));
        }
        Ok(())
    }

    /// Gives an app a new key, which it alone is ever shown with: the old one stops working.
    pub fn renew_app_key(&self, id: &str) -> Result<(ClientApp, String)> {
        let key = new_key();
        let changed = self.connect()?.execute(
            "UPDATE apps SET key_hash = ?2, key_hint = ?3, last_used = NULL WHERE id = ?1",
            params![id, key_hash(&key), key_hint(&key)],
        )?;
        if changed == 0 {
            return Err(Error::Missing("App not found."));
        }
        let app = self.apps()?.into_iter().find(|app| app.id == id);
        Ok((app.ok_or(Error::Missing("App not found."))?, key))
    }

    pub fn delete_app(&self, id: &str) -> Result<()> {
        let changed = self
            .connect()?
            .execute("DELETE FROM apps WHERE id = ?1", [id])?;
        if changed == 0 {
            return Err(Error::Missing("App not found."));
        }
        Ok(())
    }

    /// The app a key is of, marking it used; none for a key no app has.
    pub fn app_of_key(&self, key: &str) -> Result<Option<ClientApp>> {
        if !key.starts_with(KEY_PREFIX) {
            return Ok(None);
        }
        let hash = key_hash(key);
        let db = self.connect()?;
        // the hash is looked up, not the key: what an index compares reveals nothing of it
        let found: Option<(String, Option<i64>)> = db
            .query_row(
                "SELECT id, last_used FROM apps WHERE key_hash = ?1",
                [&hash],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((id, last_used)) = found else {
            return Ok(None);
        };
        let now = now_ms();
        if last_used.is_none_or(|used| now - used >= USE_MARKED_EVERY) {
            db.execute(
                "UPDATE apps SET last_used = ?2 WHERE id = ?1",
                params![id, now],
            )?;
        }
        drop(db);
        Ok(self.apps()?.into_iter().find(|app| app.id == id))
    }

    /// Offers a skill to these apps, and to no others.
    pub fn set_skill_apps(&self, skill_id: &str, app_ids: &[String]) -> Result<()> {
        let builtin = self.builtin_skills && builtins().iter().any(|b| b.skill.id == skill_id);
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let known = builtin
            || (!is_builtin(skill_id)
                && tx
                    .query_row("SELECT 1 FROM skills WHERE id = ?1", [skill_id], |_| Ok(()))
                    .optional()?
                    .is_some());
        if !known {
            return Err(Error::Missing("Skill not found."));
        }
        tx.execute("DELETE FROM skill_apps WHERE skill_id = ?1", [skill_id])?;
        for app_id in app_ids {
            let app = tx
                .query_row("SELECT 1 FROM apps WHERE id = ?1", [app_id], |_| Ok(()))
                .optional()?;
            if app.is_none() {
                return Err(Error::Missing("App not found."));
            }
            tx.execute(
                "INSERT OR IGNORE INTO skill_apps (skill_id, app_id) VALUES (?1, ?2)",
                params![skill_id, app_id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::Skill;
    use super::*;

    fn skill(id: &str) -> Skill {
        Skill {
            id: id.into(),
            name: id.into(),
            description: String::new(),
            text: "Do it.".into(),
            updated: 1,
            files: Vec::new(),
            document_type: None,
            manual: false,
        }
    }

    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        store.save_skill(skill("portraits")).unwrap();
        store.save_skill(skill("scenes")).unwrap();
        (dir, store)
    }

    #[test]
    fn an_app_s_key_is_shown_once_and_kept_only_as_its_hash() {
        let (dir, store) = store();
        let (app, key) = store.add_app("  Loom ").unwrap();
        assert_eq!(app.name, "Loom");
        assert!(key.starts_with("nk_") && key.len() == 46, "{key}");
        assert_eq!(app.key_hint, key[key.len() - 4..]);
        let db = rusqlite::Connection::open(dir.path().join("nektar.db")).unwrap();
        let kept: String = db
            .query_row("SELECT key_hash FROM apps", [], |row| row.get(0))
            .unwrap();
        assert_eq!(kept, key_hash(&key));
        assert!(!kept.contains(&key[3..]));
        assert_eq!(store.apps().unwrap(), vec![app]);
    }

    #[test]
    fn a_key_finds_its_app_and_marks_it_used_and_another_finds_none() {
        let (_dir, store) = store();
        let (app, key) = store.add_app("Loom").unwrap();
        let found = store.app_of_key(&key).unwrap().unwrap();
        assert_eq!(found.id, app.id);
        assert!(found.last_used.is_some());
        assert_eq!(store.app_of_key("nk_nope").unwrap(), None);
        assert_eq!(store.app_of_key("Bearer x").unwrap(), None);
        assert_eq!(store.app_of_key(&key[..key.len() - 1]).unwrap(), None);
    }

    #[test]
    fn a_new_key_stops_the_old_one() {
        let (_dir, store) = store();
        let (app, old) = store.add_app("Loom").unwrap();
        let (renewed, new) = store.renew_app_key(&app.id).unwrap();
        assert_ne!(old, new);
        assert_eq!(renewed.key_hint, new[new.len() - 4..]);
        assert_eq!(store.app_of_key(&old).unwrap(), None);
        assert_eq!(store.app_of_key(&new).unwrap().unwrap().id, app.id);
    }

    #[test]
    fn names_are_one_each_case_aside_and_not_empty() {
        let (_dir, store) = store();
        let (app, _) = store.add_app("Loom").unwrap();
        assert!(matches!(store.add_app("loom"), Err(Error::Conflict(_))));
        assert!(matches!(store.add_app("  "), Err(Error::Invalid(_))));
        assert!(matches!(
            store.add_app(&"x".repeat(65)),
            Err(Error::Invalid(_))
        ));
        store.rename_app(&app.id, "Loom engine").unwrap();
        assert_eq!(store.apps().unwrap()[0].name, "Loom engine");
        assert!(matches!(
            store.rename_app("gone", "x"),
            Err(Error::Missing(_))
        ));
    }

    #[test]
    fn skills_are_offered_to_apps_and_go_with_either() {
        let (_dir, store) = store();
        let (loom, _) = store.add_app("Loom").unwrap();
        let (other, _) = store.add_app("Other").unwrap();
        store
            .set_skill_apps("portraits", &[loom.id.clone(), other.id.clone()])
            .unwrap();
        store
            .set_skill_apps("scenes", std::slice::from_ref(&loom.id))
            .unwrap();
        let skills = |id: &str| {
            store
                .apps()
                .unwrap()
                .into_iter()
                .find(|app| app.id == id)
                .unwrap()
                .skills
        };
        assert_eq!(skills(&loom.id), ["portraits", "scenes"]);
        assert_eq!(skills(&other.id), ["portraits"]);
        // replaced, not added to
        store.set_skill_apps("portraits", &[]).unwrap();
        assert_eq!(skills(&other.id), Vec::<String>::new());
        // a skill's rows go with it, an app's with the app
        store.delete_skill("scenes").unwrap();
        assert_eq!(skills(&loom.id), Vec::<String>::new());
        store
            .set_skill_apps("portraits", std::slice::from_ref(&loom.id))
            .unwrap();
        store.delete_app(&loom.id).unwrap();
        assert_eq!(store.apps().unwrap().len(), 1);
        assert!(matches!(
            store.set_skill_apps("portraits", std::slice::from_ref(&loom.id)),
            Err(Error::Missing(_))
        ));
        assert!(matches!(
            store.set_skill_apps("gone", &[]),
            Err(Error::Missing(_))
        ));
    }
}
