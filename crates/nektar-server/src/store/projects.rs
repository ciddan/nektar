//! Projects: folders the user puts conversations in. A conversation is in one or none; projects
//! keep the order the user gives them, and deleting one deletes the conversations in it.

use rusqlite::{OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use super::{Error, Result, Store, now_ms};

/// The longest a project's name may be, in characters.
const NAME_MAX: usize = 200;

#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub name: String,
    /// where it is in the list: lowest first
    pub position: i64,
    pub created: i64,
    /// how many conversations are in it; set by the store
    pub count: i64,
}

/// A name as kept: trimmed, and neither empty nor too long.
fn project_name(name: &str) -> Result<&str> {
    let name = name.trim();
    if name.is_empty() {
        return Err(Error::Invalid("A project needs a name."));
    }
    if name.chars().count() > NAME_MAX {
        return Err(Error::Invalid("That name is too long."));
    }
    Ok(name)
}

impl Store {
    /// Every project, in the user's order, with how many conversations each holds.
    pub fn projects(&self) -> Result<Vec<Project>> {
        let db = self.connect()?;
        let mut stmt = db.prepare(
            "SELECT p.id, p.name, p.position, p.created,
                 (SELECT COUNT(*) FROM conversations AS c WHERE c.project_id = p.id)
             FROM projects AS p ORDER BY p.position, p.created, p.id",
        )?;
        Ok(stmt
            .query_map([], |row| {
                Ok(Project {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    position: row.get(2)?,
                    created: row.get(3)?,
                    count: row.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Makes a project, at the top of the list, or renames one.
    pub fn save_project(&self, id: &str, name: &str) -> Result<()> {
        if id.is_empty() {
            return Err(Error::Invalid("A project needs an id."));
        }
        let name = project_name(name)?;
        self.connect()?.execute(
            "INSERT INTO projects (id, name, position, created)
             VALUES (?1, ?2, (SELECT COALESCE(MIN(position), 1) - 1 FROM projects), ?3)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name",
            params![id, name, now_ms()],
        )?;
        Ok(())
    }

    /// Puts the projects in the order of `ids`. Any not named keep their order, after those.
    pub fn order_projects(&self, ids: &[String]) -> Result<()> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let others: Vec<String> = tx
            .prepare("SELECT id FROM projects ORDER BY position, created, id")?
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?
            .into_iter()
            .filter(|id| !ids.contains(id))
            .collect();
        {
            let mut place = tx.prepare("UPDATE projects SET position = ?1 WHERE id = ?2")?;
            for (position, id) in ids.iter().chain(&others).enumerate() {
                place.execute(params![i64::try_from(position).unwrap_or(i64::MAX), id])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Puts a conversation in a project, or with None takes it out of the one it is in. Its
    /// time stays as it is: moving a chat doesn't make it the newest.
    pub fn move_conversation(&self, id: &str, project: Option<&str>) -> Result<()> {
        let db = self.connect()?;
        if let Some(project) = project {
            let known = db
                .query_row(
                    "SELECT 1 FROM projects WHERE id = ?1",
                    [project],
                    |_| Ok(()),
                )
                .optional()?;
            if known.is_none() {
                return Err(Error::Missing("Project not found."));
            }
        }
        if db.execute(
            "UPDATE conversations SET project_id = ?1 WHERE id = ?2",
            params![project, id],
        )? == 0
        {
            return Err(Error::Missing("Conversation not found."));
        }
        Ok(())
    }

    /// The conversations in a project.
    pub fn project_conversations(&self, id: &str) -> Result<Vec<String>> {
        let db = self.connect()?;
        let mut stmt = db.prepare("SELECT id FROM conversations WHERE project_id = ?1")?;
        Ok(stmt
            .query_map([id], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Deletes a project and every conversation in it, all at once. Answers the conversations
    /// deleted, whose cloned repositories and packages the caller forgets.
    pub fn delete_project(&self, id: &str) -> Result<Vec<String>> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let chats: Vec<String> = tx
            .prepare("SELECT id FROM conversations WHERE project_id = ?1")?
            .query_map([id], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut old_images = Vec::new();
        for chat in &chats {
            old_images.extend(Self::delete_in(&tx, chat)?);
        }
        if tx.execute("DELETE FROM projects WHERE id = ?1", [id])? == 0 {
            return Err(Error::Missing("Project not found."));
        }
        old_images.sort_unstable();
        old_images.dedup();
        Self::queue_unused_files(&tx, &old_images)?;
        tx.commit()?;
        self.remove_files(&mut db);
        Ok(chats)
    }
}

#[cfg(test)]
mod tests {
    use super::super::conversations::tests::{chat, message};
    use super::super::conversations::{Fork, ForkMode};
    use super::*;

    fn names(store: &Store) -> Vec<String> {
        store
            .projects()
            .unwrap()
            .into_iter()
            .map(|p| p.name)
            .collect()
    }

    fn project_of(store: &Store, id: &str) -> Option<String> {
        store.conversation(id).unwrap().0.project_id
    }

    #[test]
    fn projects_are_made_at_the_top_renamed_and_put_in_the_user_s_order() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        store.save_project("a", " Garden ").unwrap();
        store.save_project("b", "Thesis").unwrap();
        store.save_project("c", "Recipes").unwrap();
        assert_eq!(names(&store), ["Recipes", "Thesis", "Garden"]);

        store.save_project("b", "Thesis, chapter 3").unwrap();
        assert_eq!(names(&store), ["Recipes", "Thesis, chapter 3", "Garden"]);
        assert!(matches!(
            store.save_project("b", "   "),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            store.save_project("d", &"x".repeat(NAME_MAX + 1)),
            Err(Error::Invalid(_))
        ));

        store.order_projects(&["a".into(), "c".into()]).unwrap();
        assert_eq!(names(&store), ["Garden", "Recipes", "Thesis, chapter 3"]);
        // a new one still goes at the top
        store.save_project("d", "Lisbon").unwrap();
        assert_eq!(names(&store)[0], "Lisbon");
    }

    #[test]
    fn a_chat_goes_into_a_project_and_out_and_a_save_from_the_page_leaves_it_where_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        store.save_project("p", "Garden").unwrap();
        store.save_conversation(chat("loose"), true).unwrap();
        assert_eq!(project_of(&store, "loose"), None);

        store.move_conversation("loose", Some("p")).unwrap();
        assert_eq!(project_of(&store, "loose").as_deref(), Some("p"));
        assert_eq!(store.projects().unwrap()[0].count, 1);
        let listed = store.conversations(None).unwrap();
        assert_eq!(listed[0].project_id.as_deref(), Some("p"));
        // the page's name for it
        let json = serde_json::to_value(&listed[0]).unwrap();
        assert_eq!(json["projectId"], "p");

        // a rename from a page that doesn't send it, or sends another, leaves it in
        store.save_conversation(chat("loose"), false).unwrap();
        assert_eq!(project_of(&store, "loose").as_deref(), Some("p"));
        // and moving doesn't make it the newest
        assert_eq!(store.conversation("loose").unwrap().0.updated, 1);

        store.move_conversation("loose", None).unwrap();
        assert_eq!(project_of(&store, "loose"), None);
        assert!(matches!(
            store.move_conversation("loose", Some("nope")),
            Err(Error::Missing(_))
        ));
        assert!(matches!(
            store.move_conversation("nope", Some("p")),
            Err(Error::Missing(_))
        ));
    }

    #[test]
    fn a_chat_started_in_a_project_is_saved_in_it_and_its_fork_stays_beside_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        store.save_project("p", "Garden").unwrap();
        let mut entry = chat("new");
        entry.project_id = Some("p".into());
        store
            .start_turn(
                entry,
                message("q", None, "Soil pH?", &[]),
                message("a", Some("q"), "", &[]),
            )
            .unwrap();
        assert_eq!(project_of(&store, "new").as_deref(), Some("p"));
        // one started in a project deleted meanwhile is loose
        let mut orphan = chat("orphan");
        orphan.project_id = Some("gone".into());
        store.save_conversation(orphan, true).unwrap();
        assert_eq!(project_of(&store, "orphan"), None);

        let fork = Fork {
            into: "copy".into(),
            title: "Copy".into(),
            message: "q".into(),
            leaf: None,
            mode: ForkMode::To,
            summary: None,
        };
        store.fork("new", fork).unwrap();
        assert_eq!(project_of(&store, "copy").as_deref(), Some("p"));
        assert_eq!(store.projects().unwrap()[0].count, 2);
    }

    #[test]
    fn deleting_a_project_deletes_its_chats_and_the_files_only_they_used() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let only = store.upload("image/png", b"only theirs").unwrap();
        let shared = store.upload("image/png", b"shared").unwrap();
        store.save_project("p", "Thesis").unwrap();
        store.save_project("empty", "Recipes").unwrap();
        for (id, images) in [
            ("in-1", vec![only.as_str(), shared.as_str()]),
            ("in-2", vec![only.as_str()]),
            ("out", vec![shared.as_str()]),
        ] {
            store.save_conversation(chat(id), true).unwrap();
            store
                .save_message(id, message(&format!("{id}-m"), None, "hi", &images))
                .unwrap();
            if id != "out" {
                store.move_conversation(id, Some("p")).unwrap();
            }
        }

        let mut deleted = store.delete_project("p").unwrap();
        deleted.sort();
        assert_eq!(deleted, ["in-1", "in-2"]);
        assert!(store.conversation("in-1").is_err());
        assert!(store.conversation("in-2").is_err());
        assert_eq!(names(&store), ["Recipes"]);
        // the loose chat, and the file it shares, stay
        assert!(store.conversation("out").is_ok());
        assert!(store.attachment(&shared).is_ok());
        assert!(store.attachment(&only).is_err());

        // an empty one goes as well; one not there is missing
        assert_eq!(store.delete_project("empty").unwrap(), Vec::<String>::new());
        assert!(matches!(
            store.delete_project("empty"),
            Err(Error::Missing(_))
        ));
        assert!(store.projects().unwrap().is_empty());
    }
}
