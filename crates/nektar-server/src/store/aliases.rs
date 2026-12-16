//! Shortcuts: the short names the user types after / in the message box to choose a skill, or an
//! item of the message box's + menu (web search, attaching a picture or a document). Each skill or
//! item has one at most, and no two have the same one.
//!
//! They are the user's own, kept apart from the skills: a skill's export leaves its shortcut
//! out, so an imported skill never brings one that clashes with the user's. The + menu's items
//! start with shortcuts of their own (migrations/015_aliases.sql), which the user may change or
//! clear.

use std::collections::BTreeMap;

use rusqlite::{OptionalExtension, TransactionBehavior, params};

use super::builtin_skills::builtins;
use super::{Error, Result, Store};

/// Each shortcut, by the skill or item it chooses: only those that have one.
pub type Aliases = BTreeMap<String, String>;

/// The message box's + menu items that a shortcut may choose, by id.
pub const MENU_ITEMS: [&str; 3] = ["menu:web", "menu:image", "menu:document"];

/// Longest shortcut, in characters.
pub const ALIAS_CHARS: usize = 32;

/// A shortcut as it is kept: in lower case, without the / it is typed after.
fn normalized(alias: &str) -> String {
    alias.trim().trim_start_matches('/').to_lowercase()
}

/// Whether a shortcut, normalized, may be kept: a letter or digit, then letters, digits, `-`
/// and `_`, up to 32 characters. It ends where a space would, so it is typed as one word.
pub fn valid_alias(alias: &str) -> bool {
    let mut chars = alias.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        && alias.chars().count() <= ALIAS_CHARS
}

impl Store {
    pub fn aliases(&self) -> Result<Aliases> {
        let db = self.connect()?;
        let mut stmt = db
            .prepare("SELECT target, alias FROM aliases WHERE alias IS NOT NULL ORDER BY target")?;
        let aliases = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(aliases)
    }

    /// Gives a skill or a + menu item its shortcut, or with none (or an empty one) clears it.
    /// Refuses one another skill or item has.
    pub fn set_alias(&self, target: &str, alias: Option<&str>) -> Result<()> {
        let alias = alias.map(normalized).filter(|a| !a.is_empty());
        if let Some(alias) = &alias
            && !valid_alias(alias)
        {
            return Err(Error::Invalid(
                "A shortcut is one word of up to 32 letters, digits, - and _, starting with a \
                 letter or a digit.",
            ));
        }
        let builtin = self.builtin_skills && builtins().iter().any(|b| b.skill.id == target);
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let known = MENU_ITEMS.contains(&target)
            || builtin
            || tx
                .query_row("SELECT 1 FROM skills WHERE id = ?1", [target], |_| Ok(()))
                .optional()?
                .is_some();
        if !known {
            return Err(Error::Missing("Skill not found."));
        }
        if let Some(alias) = &alias {
            let taken: Option<String> = tx
                .query_row(
                    "SELECT target FROM aliases WHERE alias = ?1 AND target != ?2",
                    params![alias, target],
                    |row| row.get(0),
                )
                .optional()?;
            if taken.is_some() {
                return Err(Error::Conflict(format!(
                    "/{alias} is the shortcut of another skill or + menu item already."
                )));
            }
        }
        tx.execute(
            "INSERT INTO aliases (target, alias) VALUES (?1, ?2)
             ON CONFLICT(target) DO UPDATE SET alias = excluded.alias",
            params![target, alias],
        )?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::Skill;
    use super::*;

    fn skill(id: &str, name: &str) -> Skill {
        Skill {
            id: id.into(),
            name: name.into(),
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
        store.save_skill(skill("upscale", "Upscale")).unwrap();
        store.save_skill(skill("portraits", "Portraits")).unwrap();
        (dir, store)
    }

    #[test]
    fn the_menu_items_start_with_their_shortcuts() {
        let (_dir, store) = store();
        let aliases = store.aliases().unwrap();
        assert_eq!(aliases["menu:web"], "web");
        assert_eq!(aliases["menu:image"], "image");
        assert_eq!(aliases["menu:document"], "doc");
        assert_eq!(aliases.len(), 3, "no skill has one yet");
    }

    #[test]
    fn a_shortcut_is_kept_in_lower_case_and_stays_after_reopening() {
        let (dir, store) = store();
        store.set_alias("upscale", Some(" /UpScale ")).unwrap();
        let reopened = Store::open(dir.path()).unwrap();
        assert_eq!(reopened.aliases().unwrap()["upscale"], "upscale");

        // changed, then cleared
        reopened.set_alias("upscale", Some("us")).unwrap();
        assert_eq!(reopened.aliases().unwrap()["upscale"], "us");
        reopened.set_alias("upscale", Some("")).unwrap();
        assert!(!reopened.aliases().unwrap().contains_key("upscale"));
    }

    #[test]
    fn a_shortcut_another_has_is_refused() {
        let (_dir, store) = store();
        store.set_alias("upscale", Some("up")).unwrap();
        assert!(matches!(
            store.set_alias("portraits", Some("UP")),
            Err(Error::Conflict(message)) if message.contains("/up ")
        ));
        // a + menu item's too
        assert!(matches!(
            store.set_alias("portraits", Some("web")),
            Err(Error::Conflict(_))
        ));
        // its own again is no clash
        store.set_alias("upscale", Some("up")).unwrap();
        let aliases = store.aliases().unwrap();
        assert_eq!(aliases["upscale"], "up");
        assert!(!aliases.contains_key("portraits"));
    }

    #[test]
    fn a_cleared_menu_shortcut_stays_cleared_and_frees_its_name() {
        let (dir, store) = store();
        store.set_alias("menu:web", None).unwrap();
        store.set_alias("upscale", Some("web")).unwrap();
        let aliases = Store::open(dir.path()).unwrap().aliases().unwrap();
        assert!(!aliases.contains_key("menu:web"));
        assert_eq!(aliases["upscale"], "web");
    }

    #[test]
    fn shortcuts_that_arent_one_word_are_refused() {
        let (_dir, store) = store();
        for alias in ["two words", "-up", "_up", "up!", "ü", &"x".repeat(33)] {
            assert!(
                matches!(
                    store.set_alias("upscale", Some(alias)),
                    Err(Error::Invalid(_))
                ),
                "{alias:?}"
            );
        }
        store.set_alias("upscale", Some(&"x".repeat(32))).unwrap();
        store.set_alias("upscale", Some("4k_up-scale")).unwrap();
    }

    #[test]
    fn only_a_skill_or_menu_item_has_a_shortcut() {
        let (_dir, store) = store();
        assert!(matches!(
            store.set_alias("nothing", Some("x")),
            Err(Error::Missing(_))
        ));
        assert!(matches!(
            store.set_alias("menu:other", Some("x")),
            Err(Error::Missing(_))
        ));
        // a skill that comes with Nektar
        store
            .set_alias("builtin-skill-author", Some("author"))
            .unwrap();
        assert_eq!(store.aliases().unwrap()["builtin-skill-author"], "author");
    }

    #[test]
    fn a_deleted_skills_shortcut_goes_with_it() {
        let (_dir, store) = store();
        store.set_alias("upscale", Some("up")).unwrap();
        store.delete_skill("upscale").unwrap();
        assert!(!store.aliases().unwrap().contains_key("upscale"));
        store.set_alias("portraits", Some("up")).unwrap();
    }
}
