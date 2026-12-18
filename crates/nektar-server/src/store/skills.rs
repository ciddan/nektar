//! Skills: instructions the model loads when a task calls for them, and the files they carry.

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::attachments::valid_hash;
use super::builtin_skills::{builtin_file, builtins, is_builtin};
use super::documents::valid_type;
use super::{Error, Result, Store};

/// What a model may load when a request fits it: its name and when to use it, which the model
/// always sees, and its instructions, which it reads when it loads it.
#[derive(Deserialize, Serialize, Clone)]
pub struct Skill {
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub description: String,
    pub text: String,
    pub updated: i64,
    /// what it carries, in the order they were added
    #[serde(default)]
    pub files: Vec<SkillFile>,
    /// the type of document it describes, as `character_bible`: with it loaded, the model may
    /// propose documents of that type
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_type: Option<String>,
    /// only the user chooses it, for a message: the model isn't offered it
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub manual: bool,
}

/// A file a skill carries: a file of any kind, with the user's description of it. No type is
/// kept: a tool that uses the file checks it then.
#[derive(Deserialize, Serialize, Clone, PartialEq, Debug)]
pub struct SkillFile {
    pub name: String,
    pub hash: String,
    pub mime: String,
    /// its bytes, as the store has them: what the page sends is ignored
    #[serde(default)]
    pub size: i64,
    #[serde(default)]
    pub description: String,
}

/// Most files a skill carries.
pub const SKILL_FILES: usize = 10;

/// Why a skill that comes with Nektar isn't saved or deleted.
const BUILTIN_UNCHANGED: Error = Error::Invalid(
    "This skill comes with Nektar and can't be changed: export it, and import the zip for a copy \
     of your own.",
);

/// Most a skill's file may weigh, and all of them together.
pub const SKILL_FILE_BYTES: i64 = 16 << 20;

pub const SKILL_BYTES: i64 = 32 << 20;

/// Longest description of a skill's file, in characters.
pub const SKILL_FILE_DESCRIPTION: usize = 4000;

/// Whether a skill's file may have this name: one path segment, as it is saved and as the
/// sandbox writes it, at most 100 characters.
pub fn valid_file_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= 100
        && name.trim() == name
        && !name.starts_with('.')
        && !name
            .chars()
            .any(|c| c == '/' || c == '\\' || c.is_control())
}

/// The files of the skills a reply loaded (`skills`, each with `files` of `{hash}`), as they were
/// then: kept with the reply, so a later turn reads what the model was told of. Hashes that
/// aren't valid are left out, as a skill's file can be gone from an imported chat.
pub(super) fn skill_files_of(body: &Map<String, Value>) -> Vec<&str> {
    body.get("skills")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|skill| skill.get("files")?.as_array())
        .flatten()
        .filter_map(|file| file.get("hash")?.as_str())
        .filter(|hash| valid_hash(hash))
        .collect()
}

impl Store {
    pub fn skills(&self) -> Result<Vec<Skill>> {
        let db = self.connect()?;
        let mut stmt = db.prepare(
            "SELECT id, name, description, text, updated, document_type, manual FROM skills
             ORDER BY updated DESC, id",
        )?;
        let mut skills: Vec<Skill> = stmt
            .query_map([], |row| {
                Ok(Skill {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    description: row.get(2)?,
                    text: row.get(3)?,
                    updated: row.get(4)?,
                    files: Vec::new(),
                    document_type: row.get(5)?,
                    manual: row.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut files = db.prepare(
            "SELECT f.skill_id, f.name, f.hash, f.mime, a.bytes, f.description
             FROM skill_files AS f JOIN attachments AS a ON a.hash = f.hash
             ORDER BY f.skill_id, f.position",
        )?;
        let rows = files.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                SkillFile {
                    name: row.get(1)?,
                    hash: row.get(2)?,
                    mime: row.get(3)?,
                    size: row.get(4)?,
                    description: row.get(5)?,
                },
            ))
        })?;
        for row in rows {
            let (id, file) = row?;
            if let Some(skill) = skills.iter_mut().find(|s| s.id == id) {
                skill.files.push(file);
            }
        }
        Ok(skills)
    }

    /// Lists the skills that come with Nektar, or none of them.
    pub fn with_builtin_skills(mut self, on: bool) -> Self {
        self.builtin_skills = on;
        self
    }

    /// The skills that come with Nektar, then the user's own.
    pub fn all_skills(&self) -> Result<Vec<Skill>> {
        let mut all: Vec<Skill> = if self.builtin_skills {
            builtins().iter().map(|b| b.skill.clone()).collect()
        } else {
            Vec::new()
        };
        all.extend(self.skills()?);
        Ok(all)
    }

    pub fn skill(&self, id: &str) -> Result<Skill> {
        self.all_skills()?
            .into_iter()
            .find(|skill| skill.id == id)
            .ok_or(Error::Missing("Skill not found."))
    }

    /// Saves a skill with the files it carries now. A file it no longer carries goes, unless
    /// something else names it.
    pub fn save_skill(&self, mut skill: Skill) -> Result<()> {
        if is_builtin(&skill.id) {
            return Err(BUILTIN_UNCHANGED);
        }
        // a copy of a skill that comes with Nektar: its files become the user's own
        for file in &skill.files {
            if let Some((mime, bytes)) = builtin_file(&file.hash) {
                self.upload(mime, bytes)?;
            }
        }
        skill.document_type = skill
            .document_type
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty());
        if let Some(document_type) = &skill.document_type
            && !valid_type(document_type)
        {
            return Err(Error::Invalid(
                "The type a skill describes is a short name in lower case: letters, digits and \
                 _, starting with a letter, as character_bible.",
            ));
        }
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::check_skill_files(&tx, &mut skill.files)?;
        if let Some(document_type) = &skill.document_type {
            let other: Option<String> = tx
                .query_row(
                    "SELECT name FROM skills WHERE document_type = ?1 AND id != ?2",
                    params![document_type, skill.id],
                    |row| row.get(0),
                )
                .optional()?;
            if other.is_some() {
                return Err(Error::Invalid(
                    "Another skill describes this type of document: a type has one skill.",
                ));
            }
        }
        tx.execute(
            "INSERT INTO skills (id, name, description, text, updated, document_type, manual)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, description = excluded.description,
                 text = excluded.text, updated = excluded.updated,
                 document_type = excluded.document_type, manual = excluded.manual",
            params![
                skill.id,
                skill.name,
                skill.description,
                skill.text,
                skill.updated,
                skill.document_type,
                skill.manual
            ],
        )?;
        let old_files = Self::skill_file_hashes(&tx, &skill.id)?;
        tx.execute("DELETE FROM skill_files WHERE skill_id = ?1", [&skill.id])?;
        let mut insert = tx.prepare(
            "INSERT INTO skill_files (skill_id, position, name, hash, mime, description)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        for (position, file) in skill.files.iter().enumerate() {
            insert.execute(params![
                skill.id,
                position as i64,
                file.name,
                file.hash,
                file.mime,
                file.description
            ])?;
        }
        drop(insert);
        Self::queue_unused_files(&tx, &old_files)?;
        tx.commit()?;
        self.remove_files(&mut db);
        Ok(())
    }

    /// Refuses files a skill can't carry; sets each one's size from what the store has.
    fn check_skill_files(db: &Connection, files: &mut [SkillFile]) -> Result<()> {
        if files.len() > SKILL_FILES {
            return Err(Error::Invalid("A skill carries at most 10 files."));
        }
        let mut names: Vec<String> = Vec::new();
        let mut total = 0;
        for file in files.iter_mut() {
            if !valid_file_name(&file.name) {
                return Err(Error::Invalid(
                    "A file's name can't be empty, start with a dot, hold a slash or a control \
                     character, or be longer than 100 characters.",
                ));
            }
            let lower = file.name.to_lowercase();
            if names.contains(&lower) {
                return Err(Error::Invalid(
                    "A skill can't carry two files of the same name.",
                ));
            }
            names.push(lower);
            if file.description.chars().count() > SKILL_FILE_DESCRIPTION {
                return Err(Error::Invalid(
                    "A file's description is at most 4000 characters.",
                ));
            }
            let size: Option<i64> = if valid_hash(&file.hash) {
                db.query_row(
                    "SELECT bytes FROM attachments WHERE hash = ?1",
                    [&file.hash],
                    |row| row.get(0),
                )
                .optional()?
            } else {
                None
            };
            let size = size.ok_or(Error::Invalid("A skill's file wasn't uploaded."))?;
            if size > SKILL_FILE_BYTES {
                return Err(Error::Invalid("A skill's file is at most 16 MB."));
            }
            total += size;
            file.size = size;
        }
        if total > SKILL_BYTES {
            return Err(Error::Invalid(
                "A skill's files are at most 32 MB together.",
            ));
        }
        Ok(())
    }

    fn skill_file_hashes(db: &Connection, id: &str) -> Result<Vec<String>> {
        let mut stmt = db.prepare("SELECT DISTINCT hash FROM skill_files WHERE skill_id = ?1")?;
        Ok(stmt
            .query_map([id], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn delete_skill(&self, id: &str) -> Result<()> {
        if is_builtin(id) {
            return Err(BUILTIN_UNCHANGED);
        }
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let old_files = Self::skill_file_hashes(&tx, id)?;
        tx.execute("DELETE FROM skills WHERE id = ?1", [id])?;
        tx.execute("DELETE FROM aliases WHERE target = ?1", [id])?;
        tx.execute("DELETE FROM skill_apps WHERE skill_id = ?1", [id])?;
        Self::queue_unused_files(&tx, &old_files)?;
        tx.commit()?;
        self.remove_files(&mut db);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::super::attachments::ABANDONED_AFTER;
    use super::super::attachments::tests::age;
    use super::super::conversations::tests::{chat, message};
    use super::*;

    fn skill_with(files: &[(&str, &str)]) -> Skill {
        Skill {
            id: "s".into(),
            name: "Portraits".into(),
            description: "pictures of people".into(),
            text: "Use the workflow.".into(),
            updated: 1,
            document_type: None,
            manual: false,
            files: files
                .iter()
                .map(|(name, hash)| SkillFile {
                    name: (*name).into(),
                    hash: (*hash).into(),
                    mime: "application/json".into(),
                    size: 0,
                    description: format!("what {name} is"),
                })
                .collect(),
        }
    }

    #[test]
    fn a_skill_keeps_its_files_in_order_with_their_sizes_and_descriptions() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let workflow = store.upload("application/json", b"{\"3\": {}}").unwrap();
        let words = store
            .upload("text/plain", b"blurry, extra fingers")
            .unwrap();
        store
            .save_skill(skill_with(&[
                ("portrait.json", &workflow),
                ("negatives.txt", &words),
            ]))
            .unwrap();

        let files = &store.skills().unwrap()[0].files;
        let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["portrait.json", "negatives.txt"]);
        assert_eq!(files[0].size, 9, "the store's size, not the page's 0");
        assert_eq!(files[1].description, "what negatives.txt is");
        assert_eq!(files[1].hash, words);
    }

    #[test]
    fn a_skill_refuses_files_it_cant_carry() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let hash = store.upload("text/plain", b"text").unwrap();
        let refused = |skill: Skill| matches!(store.save_skill(skill), Err(Error::Invalid(_)));

        for name in [
            "",
            ".hidden",
            "a/b",
            "a\\b",
            " padded",
            "tab\there",
            &"x".repeat(101),
        ] {
            assert!(refused(skill_with(&[(name, &hash)])), "{name:?}");
        }
        assert!(refused(skill_with(&[("a.txt", &hash), ("A.TXT", &hash)])));
        assert!(
            refused(skill_with(&[("a.txt", &"0".repeat(64))])),
            "not uploaded"
        );
        assert!(refused(skill_with(&[("a.txt", "../nektar.db")])));
        let eleven: Vec<String> = (0..11).map(|n| format!("{n}.txt")).collect();
        let many: Vec<(&str, &str)> = eleven.iter().map(|n| (n.as_str(), hash.as_str())).collect();
        assert!(refused(skill_with(&many)));
        let mut long = skill_with(&[("a.txt", &hash)]);
        long.files[0].description = "x".repeat(4001);
        assert!(refused(long));

        let big = store
            .upload("application/octet-stream", &vec![0; 16 << 20])
            .unwrap();
        assert!(store.save_skill(skill_with(&[("big.bin", &big)])).is_ok());
        let bigger = store
            .upload("application/octet-stream", &vec![1; (16 << 20) + 1])
            .unwrap();
        assert!(refused(skill_with(&[("bigger.bin", &bigger)])));
        let second = store
            .upload("application/octet-stream", &vec![2; 16 << 20])
            .unwrap();
        let third = store.upload("application/octet-stream", &[3; 1]).unwrap();
        assert!(refused(skill_with(&[
            ("1.bin", &big),
            ("2.bin", &second),
            ("3.bin", &third)
        ])));
        assert_eq!(
            store.skills().unwrap()[0].files[0].name,
            "big.bin",
            "as it was"
        );
    }

    #[test]
    fn a_skills_files_stay_past_a_day_and_go_when_it_no_longer_carries_them() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let workflow = store.upload("application/json", b"a workflow").unwrap();
        let words = store.upload("text/plain", b"some words").unwrap();
        let shared = store.upload("image/jpeg", b"a picture also sent").unwrap();
        store.save_conversation(chat("chat"), true).unwrap();
        store
            .save_message("chat", message("see", None, "see", &[&shared]))
            .unwrap();
        store
            .save_skill(skill_with(&[
                ("workflow.json", &workflow),
                ("words.txt", &words),
                ("style.jpg", &shared),
            ]))
            .unwrap();
        let long_ago = ABANDONED_AFTER + Duration::from_secs(60);
        for hash in [&workflow, &words, &shared] {
            age(&store, hash, long_ago);
        }
        let reopened = Store::open(dir.path()).unwrap();
        assert_eq!(reopened.attachment(&workflow).unwrap().1, b"a workflow");

        reopened
            .save_skill(skill_with(&[
                ("workflow.json", &workflow),
                ("style.jpg", &shared),
            ]))
            .unwrap();
        assert!(matches!(
            reopened.attachment(&words),
            Err(Error::Missing(_))
        ));
        assert!(!reopened.attachments.join(&words).exists());

        reopened.delete_skill("s").unwrap();
        assert!(matches!(
            reopened.attachment(&workflow),
            Err(Error::Missing(_))
        ));
        assert_eq!(
            reopened.attachment(&shared).unwrap().1,
            b"a picture also sent",
            "a message still names it"
        );
    }
}
