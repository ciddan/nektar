//! Projects: folders the user puts conversations in, and other projects, at most `DEPTH_MAX`
//! levels deep. A conversation is in one or none; projects keep the order the user gives them
//! among their siblings, and deleting one deletes everything inside it.

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::writing::Reads;
use super::{Error, Result, Store, now_ms};

/// The longest a project's name may be, in characters.
const NAME_MAX: usize = 200;

/// How many levels of projects there may be: a project, one inside it, and one inside that.
pub const DEPTH_MAX: usize = 3;

#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub name: String,
    /// the project it is inside, if any
    pub parent_id: Option<String>,
    /// where it is among its siblings: lowest first
    pub position: i64,
    pub created: i64,
    /// how many conversations are directly in it; set by the store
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

/// What's too deep: the reason the store gives.
const TOO_DEEP: Error = Error::Invalid("Projects go at most three levels deep.");

/// The project and every project inside it, with how far down each is: the project itself 0.
pub(super) fn subtree(db: &Reads, id: &str) -> Result<Vec<(String, usize)>> {
    let mut stmt = db.prepare(
        "WITH RECURSIVE tree(id, depth) AS (
             SELECT id, 0 FROM projects WHERE id = ?1
             UNION ALL
             SELECT p.id, tree.depth + 1 FROM projects AS p JOIN tree ON p.parent_id = tree.id
             WHERE tree.depth < 64
         )
         SELECT id, depth FROM tree",
    )?;
    Ok(stmt
        .query_map([id], |row| {
            Ok((row.get(0)?, row.get::<_, i64>(1)?.try_into().unwrap_or(0)))
        })?
        .collect::<rusqlite::Result<_>>()?)
}

/// The project and those it is inside, nearest first; a missing project is `Error::Missing`.
pub(super) fn ancestry(db: &Reads, id: &str) -> Result<Vec<String>> {
    let mut chain = Vec::new();
    let mut next = Some(id.to_owned());
    while let Some(id) = next {
        let parent: Option<Option<String>> = db
            .query_row(
                "SELECT parent_id FROM projects WHERE id = ?1",
                [&id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(parent) = parent else {
            return Err(Error::Missing("Project not found."));
        };
        if chain.contains(&id) || chain.len() > 64 {
            break; // a loop the store never makes; stop rather than spin
        }
        chain.push(id);
        next = parent;
    }
    Ok(chain)
}

/// A place first among any project's siblings: above every project there is.
fn first_place(db: &Reads) -> Result<i64> {
    Ok(db.query_row(
        "SELECT COALESCE(MIN(position), 1) - 1 FROM projects",
        [],
        |row| row.get(0),
    )?)
}

impl Store {
    /// A conversation's title and the project it is in, as its path from the top ("Work /
    /// Research"); none outside a project. One that isn't saved yet has the `title` and the project given.
    pub fn conversation_place(
        &self,
        id: &str,
        title: &str,
        project: Option<&str>,
    ) -> Result<(String, Option<String>)> {
        let db = self.connect()?;
        let row = db
            .query_row(
                "SELECT title, project_id FROM conversations WHERE id = ?1",
                [id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
            )
            .optional()?;
        let given = || (title.to_owned(), project.map(str::to_owned));
        let (title, mut next) = row.unwrap_or_else(given);
        let mut names = Vec::new();
        while let Some(project) = next.take() {
            let row = db
                .query_row(
                    "SELECT name, parent_id FROM projects WHERE id = ?1",
                    [&project],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
                )
                .optional()?;
            let Some((name, parent)) = row else { break };
            names.push(name);
            // (a loop the store never makes ends all the same)
            if names.len() < 64 {
                next = parent;
            }
        }
        names.reverse();
        Ok((title, (!names.is_empty()).then(|| names.join(" / "))))
    }

    /// Every project, in the user's order, with how many conversations each holds directly.
    pub fn projects(&self) -> Result<Vec<Project>> {
        let db = self.connect()?;
        let mut stmt = db.prepare(
            "SELECT p.id, p.name, p.parent_id, p.position, p.created,
                 (SELECT COUNT(*) FROM conversations AS c WHERE c.project_id = p.id)
             FROM projects AS p ORDER BY p.position, p.created, p.id",
        )?;
        Ok(stmt
            .query_map([], |row| {
                Ok(Project {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    parent_id: row.get(2)?,
                    position: row.get(3)?,
                    created: row.get(4)?,
                    count: row.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Makes a project, first among its siblings, inside `parent` or at the top; or renames one,
    /// which stays where it is.
    pub fn save_project(&self, id: &str, name: &str, parent: Option<&str>) -> Result<()> {
        if id.is_empty() {
            return Err(Error::Invalid("A project needs an id."));
        }
        let name = project_name(name)?;
        let mut db = self.connect()?;
        let tx = db.write()?;
        let renamed = tx.execute(
            "UPDATE projects SET name = ?1 WHERE id = ?2",
            params![name, id],
        )?;
        if renamed == 0 {
            if let Some(parent) = parent
                && ancestry(&tx, parent)?.len() >= DEPTH_MAX
            {
                return Err(TOO_DEEP);
            }
            tx.execute(
                "INSERT INTO projects (id, name, parent_id, position, created)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, name, parent, first_place(&tx)?, now_ms()],
            )?;
        } else {
            // the chats in it are given its memories by its name
            Self::drop_memory_snapshots(&tx)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Puts a project inside `parent`, first among its children, or with None at the top. A
    /// project can't go inside itself or anything inside it, nor deeper than `DEPTH_MAX`.
    pub fn move_project(&self, id: &str, parent: Option<&str>) -> Result<()> {
        let mut db = self.connect()?;
        let tx = db.write()?;
        let moved = subtree(&tx, id)?;
        if moved.is_empty() {
            return Err(Error::Missing("Project not found."));
        }
        if let Some(parent) = parent {
            let above = ancestry(&tx, parent)?;
            if above.iter().any(|p| p == id) {
                return Err(Error::Invalid("A project can't go inside itself."));
            }
            let height = moved.iter().map(|(_, depth)| depth + 1).max().unwrap_or(1);
            if above.len() + height > DEPTH_MAX {
                return Err(TOO_DEEP);
            }
        }
        let current: Option<String> = tx.query_row(
            "SELECT parent_id FROM projects WHERE id = ?1",
            [id],
            |row| row.get(0),
        )?;
        if current.as_deref() != parent {
            tx.execute(
                "UPDATE projects SET parent_id = ?1, position = ?2 WHERE id = ?3",
                params![parent, first_place(&tx)?, id],
            )?;
            // the chats in it are given other memories now
            Self::drop_memory_snapshots(&tx)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Puts the projects in the order of `ids`. Any not named keep their order, after those.
    /// Siblings are ordered among themselves; the page sends the whole tree, in order.
    pub fn order_projects(&self, ids: &[String]) -> Result<()> {
        let mut db = self.connect()?;
        let tx = db.write()?;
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
        let mut db = self.connect()?;
        let tx = db.write()?;
        Self::not_binned(&tx, id)?;
        if let Some(project) = project {
            let known = tx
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
        if tx.execute(
            "UPDATE conversations SET project_id = ?1 WHERE id = ?2",
            params![project, id],
        )? == 0
        {
            return Err(Error::Missing("Conversation not found."));
        }
        Self::drop_chat_memory_snapshots(&tx, id)?;
        tx.commit()?;
        Ok(())
    }

    /// The conversations in a project and in every project inside it.
    #[cfg(test)]
    pub fn project_conversations(&self, id: &str) -> Result<Vec<String>> {
        let db = self.connect()?;
        Self::conversations_under(&db, id)
    }

    fn conversations_under(db: &Reads, id: &str) -> Result<Vec<String>> {
        let mut chats = Vec::new();
        let mut stmt = db.prepare("SELECT id FROM conversations WHERE project_id = ?1")?;
        for (project, _) in subtree(db, id)? {
            for chat in stmt.query_map([&project], |row| row.get::<_, String>(0))? {
                chats.push(chat?);
            }
        }
        Ok(chats)
    }

    /// Deletes a project and every project inside it, all at once, and puts every conversation
    /// in any of them in the bin at time `now`, where each remembers the project it was in, and
    /// their memories among those removed; unless `busy` says a turn is running in one of them (asked with the write lock held, as
    /// [`Store::bin_conversation`] does). Answers the conversations binned.
    pub fn delete_project(
        &self,
        id: &str,
        now: i64,
        busy: impl Fn(&str) -> bool,
    ) -> Result<Vec<String>> {
        let mut db = self.connect()?;
        let tx = db.write()?;
        let mut projects = subtree(&tx, id)?;
        if projects.is_empty() {
            return Err(Error::Missing("Project not found."));
        }
        let chats = Self::conversations_under(&tx, id)?;
        if chats.iter().any(|chat| busy(chat)) {
            return Err(super::bin::answering());
        }
        // a chat already in the bin that still names one of them (none should) loses the name
        // too, keeping its time there, so no chat is left naming a project that's gone
        for chat in &chats {
            Self::bin_in(&tx, chat, now)?;
        }
        Self::remove_project_memories(&tx, id, now)?;
        // the deepest first: none is deleted while another still names it as its parent
        projects.sort_by_key(|(_, depth)| std::cmp::Reverse(*depth));
        for (project, _) in &projects {
            tx.execute("DELETE FROM projects WHERE id = ?1", [project])?;
        }
        tx.commit()?;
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
        store.save_project("a", " Garden ", None).unwrap();
        store.save_project("b", "Thesis", None).unwrap();
        store.save_project("c", "Recipes", None).unwrap();
        assert_eq!(names(&store), ["Recipes", "Thesis", "Garden"]);

        store.save_project("b", "Thesis, chapter 3", None).unwrap();
        assert_eq!(names(&store), ["Recipes", "Thesis, chapter 3", "Garden"]);
        assert!(matches!(
            store.save_project("b", "   ", None),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            store.save_project("d", &"x".repeat(NAME_MAX + 1), None),
            Err(Error::Invalid(_))
        ));

        store.order_projects(&["a".into(), "c".into()]).unwrap();
        assert_eq!(names(&store), ["Garden", "Recipes", "Thesis, chapter 3"]);
        // a new one still goes at the top
        store.save_project("d", "Lisbon", None).unwrap();
        assert_eq!(names(&store)[0], "Lisbon");
    }

    #[test]
    fn a_chat_goes_into_a_project_and_out_and_a_save_from_the_page_leaves_it_where_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        store.save_project("p", "Garden", None).unwrap();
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
    fn a_chat_whose_move_fails_halfway_stays_where_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        store.save_project("p", "Garden", None).unwrap();
        store.save_conversation(chat("loose"), true).unwrap();
        store
            .memory_snapshot("loose", "q", |_| "Given".to_owned())
            .unwrap();
        let db = store.connect().unwrap();
        db.execute(
            "CREATE TRIGGER full BEFORE DELETE ON memory_snapshots
             BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END",
            [],
        )
        .unwrap();
        assert!(store.move_conversation("loose", Some("p")).is_err());
        assert_eq!(project_of(&store, "loose"), None);
    }

    #[test]
    fn a_chat_started_in_a_project_is_saved_in_it_and_its_fork_stays_beside_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        store.save_project("p", "Garden", None).unwrap();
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
    fn deleting_a_project_bins_its_chats_which_keep_their_files_until_they_go_for_good() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let only = store.upload("image/png", b"only theirs").unwrap();
        let shared = store.upload("image/png", b"shared").unwrap();
        store.save_project("p", "Thesis", None).unwrap();
        store.save_project("empty", "Recipes", None).unwrap();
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

        let mut binned = store.delete_project("p", 10, |_| false).unwrap();
        binned.sort();
        assert_eq!(binned, ["in-1", "in-2"]);
        let listed: Vec<String> = store
            .conversations(None)
            .unwrap()
            .into_iter()
            .map(|c| c.id)
            .collect();
        assert_eq!(listed, ["out"]);
        let mut bin: Vec<String> = store.bin().unwrap().into_iter().map(|c| c.id).collect();
        bin.sort();
        assert_eq!(bin, ["in-1", "in-2"]);
        assert_eq!(names(&store), ["Recipes"]);
        // in the bin, every file stays; emptied, those only they used go
        assert!(store.attachment(&only).is_ok());
        store.purge_bin(i64::MAX, |_| false).unwrap();
        assert!(store.conversation("in-1").is_err());
        assert!(store.conversation("out").is_ok());
        assert!(store.attachment(&shared).is_ok());
        assert!(store.attachment(&only).is_err());

        // an empty one goes as well; one not there is missing
        assert_eq!(
            store.delete_project("empty", 10, |_| false).unwrap(),
            Vec::<String>::new()
        );
        assert!(matches!(
            store.delete_project("empty", 10, |_| false),
            Err(Error::Missing(_))
        ));
        assert!(store.projects().unwrap().is_empty());
    }

    fn parent_of(store: &Store, id: &str) -> Option<String> {
        store
            .projects()
            .unwrap()
            .into_iter()
            .find(|p| p.id == id)
            .unwrap()
            .parent_id
    }

    #[test]
    fn a_project_is_made_inside_another_and_a_rename_leaves_it_there() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        store.save_project("thesis", "Thesis", None).unwrap();
        store
            .save_project("ch1", "Chapter 1", Some("thesis"))
            .unwrap();
        store
            .save_project("ch2", "Chapter 2", Some("thesis"))
            .unwrap();
        assert_eq!(parent_of(&store, "ch1").as_deref(), Some("thesis"));
        // a new one goes first among its siblings
        let inside: Vec<String> = store
            .projects()
            .unwrap()
            .into_iter()
            .filter(|p| p.parent_id.as_deref() == Some("thesis"))
            .map(|p| p.name)
            .collect();
        assert_eq!(inside, ["Chapter 2", "Chapter 1"]);
        // a rename, whatever parent it names, doesn't move it
        store.save_project("ch1", "Intro", None).unwrap();
        assert_eq!(parent_of(&store, "ch1").as_deref(), Some("thesis"));
        assert!(matches!(
            store.save_project("x", "X", Some("nope")),
            Err(Error::Missing(_))
        ));
        // three levels, and no more
        store.save_project("deep", "Notes", Some("ch1")).unwrap();
        assert!(matches!(
            store.save_project("deeper", "Too far", Some("deep")),
            Err(Error::Invalid(_))
        ));
    }

    #[test]
    fn a_project_moves_in_and_out_but_never_inside_itself_or_too_deep() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        for (id, parent) in [
            ("a", None),
            ("b", Some("a")),
            ("c", Some("b")),
            ("d", None),
            ("e", None),
            ("f", Some("e")),
        ] {
            store.save_project(id, id, parent).unwrap();
        }
        store.move_project("d", Some("a")).unwrap();
        assert_eq!(parent_of(&store, "d").as_deref(), Some("a"));
        store.move_project("d", None).unwrap();
        assert_eq!(parent_of(&store, "d"), None);

        // itself, its child, its grandchild
        for into in ["a", "b", "c"] {
            assert!(
                matches!(store.move_project("a", Some(into)), Err(Error::Invalid(_))),
                "a into {into}"
            );
        }
        // e holds f: two levels, which fit under a top project but not under b
        store.move_project("e", Some("d")).unwrap();
        assert_eq!(parent_of(&store, "e").as_deref(), Some("d"));
        assert!(matches!(
            store.move_project("e", Some("b")),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            store.move_project("d", Some("a")),
            Err(Error::Invalid(_))
        ));
        assert_eq!(parent_of(&store, "e").as_deref(), Some("d"));
        assert!(matches!(
            store.move_project("nope", None),
            Err(Error::Missing(_))
        ));
        assert!(matches!(
            store.move_project("d", Some("nope")),
            Err(Error::Missing(_))
        ));
        // moving into the parent it has already keeps its place
        store.order_projects(&["f".into(), "e".into()]).unwrap();
        store.move_project("f", Some("e")).unwrap();
        assert_eq!(store.projects().unwrap()[0].id, "f");
    }

    #[test]
    fn deleting_a_project_deletes_the_projects_inside_it_and_bins_all_their_chats() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let only = store.upload("image/png", b"deep inside").unwrap();
        store.save_project("top", "Thesis", None).unwrap();
        store.save_project("mid", "Chapter 1", Some("top")).unwrap();
        store.save_project("low", "Notes", Some("mid")).unwrap();
        store.save_project("other", "Garden", None).unwrap();
        for (id, project) in [("t", "top"), ("m", "mid"), ("l", "low"), ("o", "other")] {
            store.save_conversation(chat(id), true).unwrap();
            let images: &[&str] = if id == "l" { &[only.as_str()] } else { &[] };
            store
                .save_message(id, message(&format!("{id}-m"), None, "hi", images))
                .unwrap();
            store.move_conversation(id, Some(project)).unwrap();
        }
        let mut under = store.project_conversations("mid").unwrap();
        under.sort();
        assert_eq!(under, ["l", "m"]);

        let mut binned = store.delete_project("top", 10, |_| false).unwrap();
        binned.sort();
        assert_eq!(binned, ["l", "m", "t"]);
        assert_eq!(names(&store), ["Garden"]);
        assert_eq!(store.conversations(None).unwrap().len(), 1);
        assert_eq!(store.bin().unwrap().len(), 3);
        // the project each was in is gone: restored, each is in none
        store.restore_conversation("l").unwrap();
        assert_eq!(store.conversation("l").unwrap().0.project_id, None);
        assert!(store.attachment(&only).is_ok());
    }
}
