//! The files a skill or a document carries, checked before they are kept.

use rusqlite::OptionalExtension;

use super::attachments::valid_hash;
use super::skills::SKILL_FILE_DESCRIPTION;
use super::writing::Reads;
use super::{Error, Result};

/// A file as it is checked; its `size` is set from what the store has.
pub(super) struct Carried<'a> {
    pub(super) name: &'a str,
    pub(super) hash: &'a str,
    pub(super) description: &'a str,
    pub(super) size: &'a mut i64,
}

/// What the files may be, and what is said of those that aren't.
pub(super) struct Rules {
    pub(super) most: usize,
    pub(super) too_many: &'static str,
    pub(super) valid_name: fn(&str) -> bool,
    pub(super) bad_name: &'static str,
    pub(super) same_name: &'static str,
    pub(super) not_uploaded: &'static str,
    pub(super) file_bytes: i64,
    pub(super) too_large: &'static str,
}

/// Refuses files that can't be carried. Answers how large they are together.
pub(super) fn check<'a>(
    db: &Reads,
    files: impl ExactSizeIterator<Item = Carried<'a>>,
    rules: &Rules,
) -> Result<i64> {
    if files.len() > rules.most {
        return Err(Error::Invalid(rules.too_many));
    }
    let mut names: Vec<String> = Vec::new();
    let mut total = 0;
    for file in files {
        if !(rules.valid_name)(file.name) {
            return Err(Error::Invalid(rules.bad_name));
        }
        let lower = file.name.to_lowercase();
        if names.contains(&lower) {
            return Err(Error::Invalid(rules.same_name));
        }
        names.push(lower);
        if file.description.chars().count() > SKILL_FILE_DESCRIPTION {
            return Err(Error::Invalid(
                "A file's description is at most 4000 characters.",
            ));
        }
        let size = uploaded_size(db, file.hash)?.ok_or(Error::Invalid(rules.not_uploaded))?;
        if size > rules.file_bytes {
            return Err(Error::Invalid(rules.too_large));
        }
        total += size;
        *file.size = size;
    }
    Ok(total)
}

/// How large the store's file `hash` is; none when it has none.
fn uploaded_size(db: &Reads, hash: &str) -> Result<Option<i64>> {
    if !valid_hash(hash) {
        return Ok(None);
    }
    let size = db.query_row(
        "SELECT bytes FROM attachments WHERE hash = ?1",
        [hash],
        |row| row.get(0),
    );
    Ok(size.optional()?)
}
