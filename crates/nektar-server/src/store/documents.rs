//! Documents: JSON objects the user keeps, each filed under a type and a topic, with files. The
//! model searches and reads them while it answers (turns/tools/documents.rs). Every version
//! saved is kept, with the files it had, so an earlier one can be brought back.
//!
//! The store doesn't know what a type holds. It reads two keys of a document by convention:
//! `aliases`, other names its topic goes by, for search; and `anchors`, keys such as
//! `lora:<name>` that tools look documents up by.

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::attachments::valid_hash;
use super::skills::{SKILL_FILE_DESCRIPTION, valid_file_name};
use super::{Error, Result, Store, now_ms};

/// A document as the page edits it and the model reads it: the version in use.
#[derive(Serialize, Clone, Debug)]
pub struct Document {
    pub id: String,
    pub document_type: String,
    pub topic: String,
    /// the version in use, counted from 1
    pub version: i64,
    /// always a JSON object
    pub document: Value,
    pub files: Vec<DocumentFile>,
    pub created: i64,
    pub updated: i64,
}

/// A file a document carries, with the user's description of it.
#[derive(Deserialize, Serialize, Clone, PartialEq, Debug)]
pub struct DocumentFile {
    pub name: String,
    pub hash: String,
    pub mime: String,
    /// its bytes, as the store has them: what the page sends is ignored
    #[serde(default)]
    pub size: i64,
    #[serde(default)]
    pub description: String,
}

/// A document as a list shows it.
#[derive(Serialize, Clone, Debug)]
pub struct DocumentSummary {
    pub id: String,
    pub document_type: String,
    pub topic: String,
    pub aliases: Vec<String>,
    pub version: i64,
    pub updated: i64,
    /// its keys at the top, in order
    pub keys: Vec<String>,
    pub files: usize,
}

/// A version saved, as its history shows it.
#[derive(Serialize, Clone, Debug)]
pub struct DocumentVersion {
    pub version: i64,
    pub saved: i64,
    pub document: Value,
    pub files: Vec<DocumentFile>,
    /// the proposal of the model's it came from, when the user approved one
    pub proposal: Option<String>,
}

/// What the page saves: the document as edited, and the version it was edited from.
#[derive(Deserialize, Debug)]
pub struct DocumentEdit {
    pub document_type: String,
    pub topic: String,
    pub document: Value,
    #[serde(default)]
    pub files: Vec<DocumentFile>,
    /// the version the edit started from; none for a new document
    #[serde(default)]
    pub base_version: Option<i64>,
    /// the proposal it comes from, approved: never the page's to say
    #[serde(skip)]
    pub proposal: Option<String>,
}

/// A document an anchor names: `lora:jenny2` in its `anchors`.
#[derive(Clone, Debug, PartialEq)]
pub struct Anchored {
    /// the anchor as the document has it
    pub anchor: String,
    pub document_type: String,
    pub topic: String,
}

/// Settings' limits on documents (the Documents card).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DocumentLimits {
    /// how many documents a search lists
    pub listed: usize,
    /// how many times the model may search or read documents in one answer
    pub reads: usize,
    /// how much of a document one read gives the model, in characters
    pub read_chars: usize,
    /// how many files a document carries
    pub files: usize,
    /// how large one of them may be, in MB
    pub file_mb: usize,
    /// how many changes to documents the model may propose in one answer
    pub proposals: usize,
}

impl DocumentLimits {
    pub const LISTED: usize = 20;
    pub const MOST_LISTED: usize = 200;
    pub const READS: usize = 20;
    pub const MOST_READS: usize = 200;
    pub const READ_CHARS: usize = 12_000;
    pub const LEAST_READ_CHARS: usize = 1000;
    pub const MOST_READ_CHARS: usize = 100_000;
    pub const FILES: usize = 20;
    pub const MOST_FILES: usize = 200;
    pub const PROPOSALS: usize = 50;
    pub const MOST_PROPOSALS: usize = 500;
    pub const FILE_MB: usize = 16;
    /// as large as the page uploads a file (`/store/files`)
    pub const MOST_FILE_MB: usize = 100;
    /// The largest zip file of documents, exported or imported, in bytes. Not a setting: an
    /// export larger than an import takes couldn't be brought back.
    pub const MOST_ZIP_BYTES: usize = 512 << 20;

    pub fn from_settings(settings: &Map<String, Value>) -> Self {
        let number = |key: &str| {
            settings
                .get(key)
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok())
        };
        DocumentLimits {
            listed: number("documentsListed")
                .map_or(Self::LISTED, |n| n.clamp(1, Self::MOST_LISTED)),
            reads: number("documentReads").map_or(Self::READS, |n| n.clamp(1, Self::MOST_READS)),
            read_chars: number("documentsReadChars").map_or(Self::READ_CHARS, |n| {
                n.clamp(Self::LEAST_READ_CHARS, Self::MOST_READ_CHARS)
            }),
            files: number("documentFiles").map_or(Self::FILES, |n| n.clamp(1, Self::MOST_FILES)),
            file_mb: number("documentFileMb")
                .map_or(Self::FILE_MB, |n| n.clamp(1, Self::MOST_FILE_MB)),
            proposals: number("documentProposals")
                .map_or(Self::PROPOSALS, |n| n.clamp(1, Self::MOST_PROPOSALS)),
        }
    }

    pub(super) fn file_bytes(self) -> i64 {
        i64::try_from(self.file_mb).unwrap_or(i64::MAX) << 20
    }
}

impl Default for DocumentLimits {
    fn default() -> Self {
        Self::from_settings(&Map::new())
    }
}

/// The longest type and topic, in characters.
const MOST_TYPE: usize = 40;
const MOST_TOPIC: usize = 100;
/// The longest topic or file name in bytes: a longer one is cut as the sandbox's folder or
/// file name (`sandbox::safe_name`), which the model wouldn't find by the name it was told.
const MOST_NAME_BYTES: usize = 200;

/// Whether a document type is one: a short identifier, `character_bible`, lower case.
pub fn valid_type(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && name.len() <= MOST_TYPE
}

/// Whether a topic is one: any short text that is also a folder's name in the sandbox, as
/// `/work/in/documents/<type>/<topic>/`.
pub fn valid_topic(topic: &str) -> bool {
    !topic.is_empty()
        && topic.chars().count() <= MOST_TOPIC
        && topic.len() <= MOST_NAME_BYTES
        && topic.trim() == topic
        && !topic.starts_with('.')
        && !topic
            .chars()
            .any(|c| c == '/' || c == '\\' || c.is_control())
}

/// The strings a document's key holds: a list of them, or one.
fn strings_at(document: &Value, key: &str) -> Vec<String> {
    match document.get(key) {
        Some(Value::String(one)) => vec![one.clone()],
        Some(Value::Array(many)) => many
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    }
}

/// Every string a JSON value holds, in order, for search.
fn all_strings(value: &Value, into: &mut Vec<String>) {
    match value {
        Value::String(text) => into.push(text.clone()),
        Value::Array(items) => items.iter().for_each(|item| all_strings(item, into)),
        Value::Object(fields) => fields.values().for_each(|field| all_strings(field, into)),
        _ => {}
    }
}

/// A search's words as an FTS5 query: each word as it is or the start of one, all of them
/// (`all`) or any. None for a search without words.
pub(super) fn match_query(query: &str, all: bool) -> Option<String> {
    let words: Vec<String> = query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(|word| format!("\"{word}\"*"))
        .collect();
    (!words.is_empty()).then(|| words.join(if all { " " } else { " OR " }))
}

/// The SQL for a document's version in use: `d` the document, `v` the version.
const CURRENT: &str = "documents AS d JOIN document_versions AS v
     ON v.document_id = d.id AND v.version = d.version";

impl Store {
    /// Every document, by type and topic.
    pub fn documents(&self) -> Result<Vec<DocumentSummary>> {
        let db = self.connect()?;
        Self::summaries(&db, "1", [])
    }

    /// The documents a `where` clause over `d` and `v` takes, by type and topic.
    fn summaries<P: rusqlite::Params>(
        db: &Connection,
        filter: &str,
        values: P,
    ) -> Result<Vec<DocumentSummary>> {
        let mut stmt = db.prepare(&format!(
            "SELECT d.id, d.document_type, d.topic, d.version, d.updated, v.body,
                 (SELECT count(*) FROM document_files AS f
                  WHERE f.document_id = d.id AND f.version = d.version)
             FROM {CURRENT} WHERE {filter}
             ORDER BY d.document_type, d.topic COLLATE NOCASE"
        ))?;
        let rows = stmt.query_map(values, |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, i64>(6)?,
            ))
        })?;
        let mut summaries = Vec::new();
        for row in rows {
            let (id, document_type, topic, version, updated, body, files) = row?;
            let document: Value = serde_json::from_str(&body)?;
            summaries.push(DocumentSummary {
                id,
                document_type,
                topic,
                aliases: strings_at(&document, "aliases"),
                version,
                updated,
                keys: document
                    .as_object()
                    .map(|fields| fields.keys().cloned().collect())
                    .unwrap_or_default(),
                files: usize::try_from(files).unwrap_or_default(),
            });
        }
        Ok(summaries)
    }

    /// The types there are, each with how many documents it has.
    pub fn document_types(&self) -> Result<Vec<(String, usize)>> {
        let db = self.connect()?;
        let mut stmt = db.prepare(
            "SELECT document_type, count(*) FROM documents
             GROUP BY document_type ORDER BY document_type",
        )?;
        let types = stmt
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    usize::try_from(row.get::<_, i64>(1)?).unwrap_or_default(),
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(types)
    }

    pub fn document(&self, id: &str) -> Result<Document> {
        let db = self.connect()?;
        Self::document_in(&db, id)?.ok_or(Error::Missing("Document not found."))
    }

    pub(super) fn document_in(db: &Connection, id: &str) -> Result<Option<Document>> {
        let found = db
            .query_row(
                &format!(
                    "SELECT d.document_type, d.topic, d.version, d.created, d.updated, v.body
                     FROM {CURRENT} WHERE d.id = ?1"
                ),
                [id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, i64>(3)?,
                        row.get::<_, i64>(4)?,
                        row.get::<_, String>(5)?,
                    ))
                },
            )
            .optional()?;
        let Some((document_type, topic, version, created, updated, body)) = found else {
            return Ok(None);
        };
        Ok(Some(Document {
            id: id.to_owned(),
            document_type,
            topic,
            version,
            document: serde_json::from_str(&body)?,
            files: Self::version_files(db, id, version)?,
            created,
            updated,
        }))
    }

    pub(super) fn version_files(
        db: &Connection,
        id: &str,
        version: i64,
    ) -> Result<Vec<DocumentFile>> {
        let mut stmt = db.prepare(
            "SELECT f.name, f.hash, f.mime, a.bytes, f.description
             FROM document_files AS f JOIN attachments AS a ON a.hash = f.hash
             WHERE f.document_id = ?1 AND f.version = ?2 ORDER BY f.position",
        )?;
        let files = stmt
            .query_map(params![id, version], |row| {
                Ok(DocumentFile {
                    name: row.get(0)?,
                    hash: row.get(1)?,
                    mime: row.get(2)?,
                    size: row.get(3)?,
                    description: row.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(files)
    }

    /// The document of a type with a topic, or one of its aliases, case aside.
    pub fn document_named(&self, document_type: &str, topic: &str) -> Result<Option<Document>> {
        let db = self.connect()?;
        let by_topic: Option<String> = db
            .query_row(
                "SELECT id FROM documents WHERE document_type = ?1 AND topic = ?2",
                params![document_type, topic.trim()],
                |row| row.get(0),
            )
            .optional()?;
        let id = match by_topic {
            Some(id) => Some(id),
            None => db
                .query_row(
                    &format!(
                        "SELECT d.id FROM {CURRENT}, json_each(v.body, '$.aliases') AS a
                         WHERE d.document_type = ?1 AND a.type = 'text'
                           AND lower(a.value) = lower(?2)
                         ORDER BY d.topic LIMIT 1"
                    ),
                    params![document_type, topic.trim()],
                    |row| row.get(0),
                )
                .optional()?,
        };
        match id {
            Some(id) => Self::document_in(&db, &id),
            None => Ok(None),
        }
    }

    /// Saves a document: a new one under `id`, or a new version of the one there. An edit that
    /// changes nothing of the version in use makes none; one that only renames it changes its
    /// type and topic in place. Answers the document as saved.
    pub fn save_document(
        &self,
        id: &str,
        edit: DocumentEdit,
        limits: DocumentLimits,
    ) -> Result<Document> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::save_in(&tx, id, edit, limits)?;
        let saved = Self::document_in(&tx, id)?.ok_or(Error::Missing("Document not found."))?;
        tx.commit()?;
        Ok(saved)
    }

    /// Saves a document as [`Store::save_document`] does, in a transaction of the caller's.
    pub(super) fn save_in(
        tx: &Connection,
        id: &str,
        mut edit: DocumentEdit,
        limits: DocumentLimits,
    ) -> Result<()> {
        let document_type = edit.document_type.trim().to_owned();
        let topic = edit.topic.trim().to_owned();
        if !valid_type(&document_type) {
            return Err(Error::Invalid(
                "A document's type is a short name in lower case: letters, digits and _, \
                 starting with a letter, as character_bible.",
            ));
        }
        if !valid_topic(&topic) {
            return Err(Error::Invalid(
                "A document's topic can't be empty, start with a dot, hold a slash or a control \
                 character, or be longer than 100 characters (200 bytes).",
            ));
        }
        if !edit.document.is_object() {
            return Err(Error::Invalid("A document is a JSON object."));
        }
        check_files(tx, &mut edit.files, limits)?;
        let taken: Option<String> = tx
            .query_row(
                "SELECT id FROM documents WHERE document_type = ?1 AND topic = ?2 AND id != ?3",
                params![document_type, topic, id],
                |row| row.get(0),
            )
            .optional()?;
        if taken.is_some() {
            return Err(Error::Invalid(
                "Another document of this type has this topic.",
            ));
        }
        let now = now_ms();
        let existing = Self::document_in(tx, id)?;
        match &existing {
            Some(current)
                if edit
                    .base_version
                    .is_some_and(|base| base != current.version) =>
            {
                return Err(Error::Invalid(
                    "This document was saved elsewhere since it was opened: discard your changes \
                     to see it as it is now, then make them again.",
                ));
            }
            Some(current) => {
                let same = same_json(&current.document, &edit.document)
                    && same_files(&current.files, &edit.files);
                if !same {
                    let version = Self::next_version(tx, id)?;
                    Self::insert_version(tx, id, version, &edit, now)?;
                    tx.execute(
                        "UPDATE documents SET version = ?2 WHERE id = ?1",
                        params![id, version],
                    )?;
                }
                if !same || current.document_type != document_type || current.topic != topic {
                    tx.execute(
                        "UPDATE documents SET document_type = ?2, topic = ?3, updated = ?4
                         WHERE id = ?1",
                        params![id, document_type, topic, now],
                    )?;
                }
            }
            None if edit.base_version.is_some() => {
                return Err(Error::Missing("Document not found."));
            }
            None => {
                tx.execute(
                    "INSERT INTO documents (id, document_type, topic, version, created, updated)
                     VALUES (?1, ?2, ?3, 1, ?4, ?4)",
                    params![id, document_type, topic, now],
                )?;
                Self::insert_version(tx, id, 1, &edit, now)?;
            }
        }
        Self::index_document(tx, id)
    }

    fn next_version(db: &Connection, id: &str) -> Result<i64> {
        Ok(db.query_row(
            "SELECT coalesce(max(version), 0) + 1 FROM document_versions WHERE document_id = ?1",
            [id],
            |row| row.get(0),
        )?)
    }

    /// Adds `edit`'s document and files as version `version` of document `id`.
    fn insert_version(
        db: &Connection,
        id: &str,
        version: i64,
        edit: &DocumentEdit,
        saved: i64,
    ) -> Result<()> {
        let (document, files) = (&edit.document, &edit.files);
        db.execute(
            "INSERT INTO document_versions (document_id, version, body, saved, proposal)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                id,
                version,
                serde_json::to_string(document)?,
                saved,
                edit.proposal
            ],
        )?;
        let mut insert = db.prepare(
            "INSERT INTO document_files
                 (document_id, version, position, name, hash, mime, description)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        for (position, file) in files.iter().enumerate() {
            insert.execute(params![
                id,
                version,
                position as i64,
                file.name,
                file.hash,
                file.mime,
                file.description
            ])?;
        }
        Ok(())
    }

    /// Writes what a search reads of the document's version in use.
    fn index_document(db: &Connection, id: &str) -> Result<()> {
        db.execute("DELETE FROM documents_text WHERE document_id = ?1", [id])?;
        let Some(document) = Self::document_in(db, id)? else {
            return Ok(());
        };
        let mut strings = Vec::new();
        all_strings(&document.document, &mut strings);
        db.execute(
            "INSERT INTO documents_text (document_id, topic, aliases, body) VALUES (?1, ?2, ?3, ?4)",
            params![
                id,
                document.topic,
                strings_at(&document.document, "aliases").join("\n"),
                strings.join("\n")
            ],
        )?;
        Ok(())
    }

    /// Every version of a document, the latest first.
    pub fn document_versions(&self, id: &str) -> Result<Vec<DocumentVersion>> {
        let db = self.connect()?;
        if Self::document_in(&db, id)?.is_none() {
            return Err(Error::Missing("Document not found."));
        }
        let mut stmt = db.prepare(
            "SELECT version, saved, body, proposal FROM document_versions
             WHERE document_id = ?1 ORDER BY version DESC",
        )?;
        let rows: Vec<(i64, i64, String, Option<String>)> = stmt
            .query_map([id], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        rows.into_iter()
            .map(|(version, saved, body, proposal)| {
                Ok(DocumentVersion {
                    version,
                    saved,
                    document: serde_json::from_str(&body)?,
                    files: Self::version_files(&db, id, version)?,
                    proposal,
                })
            })
            .collect()
    }

    /// Brings back an earlier version of a document, with its files, as a new version.
    pub fn restore_document(&self, id: &str, version: i64) -> Result<Document> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if Self::document_in(&tx, id)?.is_none() {
            return Err(Error::Missing("Document not found."));
        }
        let body: Option<String> = tx
            .query_row(
                "SELECT body FROM document_versions WHERE document_id = ?1 AND version = ?2",
                params![id, version],
                |row| row.get(0),
            )
            .optional()?;
        let body = body.ok_or(Error::Missing("The document has no such version."))?;
        let files = Self::version_files(&tx, id, version)?;
        let next = Self::next_version(&tx, id)?;
        let now = now_ms();
        let restored = DocumentEdit {
            document_type: String::new(),
            topic: String::new(),
            document: serde_json::from_str(&body)?,
            files,
            base_version: None,
            proposal: None,
        };
        Self::insert_version(&tx, id, next, &restored, now)?;
        tx.execute(
            "UPDATE documents SET version = ?2, updated = ?3 WHERE id = ?1",
            params![id, next, now],
        )?;
        Self::index_document(&tx, id)?;
        let restored = Self::document_in(&tx, id)?.ok_or(Error::Missing("Document not found."))?;
        tx.commit()?;
        Ok(restored)
    }

    /// Deletes a document with all its versions. Its files go, unless something else names them.
    pub fn delete_document(&self, id: &str) -> Result<()> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let hashes: Vec<String> = {
            let mut stmt =
                tx.prepare("SELECT DISTINCT hash FROM document_files WHERE document_id = ?1")?;
            stmt.query_map([id], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        if tx.execute("DELETE FROM documents WHERE id = ?1", [id])? == 0 {
            return Err(Error::Missing("Document not found."));
        }
        tx.execute("DELETE FROM documents_text WHERE document_id = ?1", [id])?;
        Self::queue_unused_files(&tx, &hashes)?;
        tx.commit()?;
        self.remove_files(&mut db);
        Ok(())
    }

    /// The documents a search finds, best first, of one type or all: at most `most`, and how
    /// many there are. A search finds a document by any word of its topic, its aliases or its
    /// text, or the start of one; all the words first, and any of them when none has them all.
    /// Without words, it lists the documents by topic.
    pub fn search_documents(
        &self,
        query: &str,
        document_type: Option<&str>,
        most: usize,
    ) -> Result<(Vec<DocumentSummary>, usize)> {
        let db = self.connect()?;
        let of_type =
            |summary: &DocumentSummary| document_type.is_none_or(|t| summary.document_type == t);
        let Some(all) = match_query(query, true) else {
            let mut found = Self::summaries(&db, "1", [])?;
            found.retain(of_type);
            let total = found.len();
            found.truncate(most);
            return Ok((found, total));
        };
        let summaries = Self::summaries(&db, "1", [])?;
        // of the type asked: a match of all the words in another type doesn't keep any of them
        // from finding one of this type
        let found_by = |query: &str| -> Result<Vec<DocumentSummary>> {
            Ok(Self::matching(&db, query)?
                .iter()
                .filter_map(|id| summaries.iter().find(|s| &s.id == id).cloned())
                .filter(of_type)
                .collect())
        };
        let mut found = found_by(&all)?;
        if found.is_empty()
            && let Some(any) = match_query(query, false)
        {
            found = found_by(&any)?;
        }
        let total = found.len();
        found.truncate(most);
        Ok((found, total))
    }

    /// The ids of the documents an FTS5 query matches, best first.
    fn matching(db: &Connection, query: &str) -> Result<Vec<String>> {
        let mut stmt = db.prepare(
            "SELECT document_id FROM documents_text WHERE documents_text MATCH ?1 ORDER BY rank",
        )?;
        let ids = stmt
            .query_map([query], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(ids)
    }

    /// The documents with an anchor that starts with `prefix` (`lora:`), case aside: each
    /// anchor with the document that has it.
    pub fn anchored(&self, prefix: &str) -> Result<Vec<Anchored>> {
        let db = self.connect()?;
        let pattern = format!(
            "{}%",
            prefix
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        );
        let mut stmt = db.prepare(&format!(
            "SELECT a.value, d.document_type, d.topic
             FROM {CURRENT}, json_each(v.body, '$.anchors') AS a
             WHERE a.type = 'text' AND a.value LIKE ?1 ESCAPE '\\'
             ORDER BY d.document_type, d.topic"
        ))?;
        let found = stmt
            .query_map([pattern], |row| {
                Ok(Anchored {
                    anchor: row.get(0)?,
                    document_type: row.get(1)?,
                    topic: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(found)
    }
}

/// Whether a document's file can have this name: a skill's file's name, no longer in bytes than
/// the sandbox keeps it.
pub fn valid_document_file_name(name: &str) -> bool {
    valid_file_name(name) && name.len() <= MOST_NAME_BYTES
}

/// Whether two documents are the same, the order of their keys included: a JSON object's
/// equality ignores it, but the model reads a document in that order.
fn same_json(a: &Value, b: &Value) -> bool {
    let text = |value: &Value| serde_json::to_string(value).unwrap_or_default();
    text(a) == text(b)
}

/// Whether two lists of files are the same files, in the same order, with the same descriptions.
fn same_files(a: &[DocumentFile], b: &[DocumentFile]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a.name == b.name
                && a.hash == b.hash
                && a.mime == b.mime
                && a.description == b.description
        })
}

/// Refuses files a document can't carry; sets each one's size from what the store has.
pub(super) fn check_files(
    db: &Connection,
    files: &mut [DocumentFile],
    limits: DocumentLimits,
) -> Result<()> {
    if files.len() > limits.files {
        return Err(Error::Invalid(
            "A document carries more files than Settings allow (Documents, \"Files a document \
             carries\").",
        ));
    }
    let mut names: Vec<String> = Vec::new();
    for file in files.iter_mut() {
        if !valid_document_file_name(&file.name) {
            return Err(Error::Invalid(
                "A file's name can't be empty, start with a dot, hold a slash or a control \
                 character, or be longer than 100 characters (200 bytes).",
            ));
        }
        let lower = file.name.to_lowercase();
        if names.contains(&lower) {
            return Err(Error::Invalid(
                "A document can't carry two files of the same name.",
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
        let size = size.ok_or(Error::Invalid("A document's file wasn't uploaded."))?;
        if size > limits.file_bytes() {
            return Err(Error::Invalid(
                "A document's file is larger than Settings allow (Documents, \"A file's size\").",
            ));
        }
        file.size = size;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use std::time::Duration;

    use serde_json::json;

    use super::super::attachments::ABANDONED_AFTER;
    use super::super::attachments::tests::age;
    use super::*;

    pub(crate) fn edit(document_type: &str, topic: &str, document: Value) -> DocumentEdit {
        DocumentEdit {
            document_type: document_type.into(),
            topic: topic.into(),
            document,
            files: Vec::new(),
            base_version: None,
            proposal: None,
        }
    }

    fn file(name: &str, hash: &str) -> DocumentFile {
        DocumentFile {
            name: name.into(),
            hash: hash.into(),
            mime: "image/png".into(),
            size: 0,
            description: format!("what {name} is"),
        }
    }

    #[test]
    fn a_document_keeps_every_version_and_one_can_be_brought_back() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let limits = DocumentLimits::default();
        let first = store
            .save_document(
                "d",
                edit("character_bible", "Jenny", json!({"look": "red hair"})),
                limits,
            )
            .unwrap();
        assert_eq!(first.version, 1);

        let mut second = edit("character_bible", "Jenny", json!({"look": "blue hair"}));
        second.base_version = Some(1);
        assert_eq!(store.save_document("d", second, limits).unwrap().version, 2);

        // the same again: no new version
        let mut same = edit("character_bible", "Jenny", json!({"look": "blue hair"}));
        same.base_version = Some(2);
        assert_eq!(store.save_document("d", same, limits).unwrap().version, 2);

        // an edit made from the first version, after the second was saved
        let mut stale = edit("character_bible", "Jenny", json!({"look": "green hair"}));
        stale.base_version = Some(1);
        assert!(matches!(
            store.save_document("d", stale, limits),
            Err(Error::Invalid(_))
        ));

        let versions = store.document_versions("d").unwrap();
        let numbers: Vec<i64> = versions.iter().map(|v| v.version).collect();
        assert_eq!(numbers, [2, 1]);
        assert_eq!(versions[1].document["look"], "red hair");

        let restored = store.restore_document("d", 1).unwrap();
        assert_eq!(restored.version, 3);
        assert_eq!(restored.document["look"], "red hair");
        assert_eq!(store.document_versions("d").unwrap().len(), 3);

        // the same keys in another order are another version: the model reads them in order
        let mut first = edit(
            "character_bible",
            "Jenny",
            json!({"prompting": "1girl", "look": "red hair"}),
        );
        first.base_version = Some(3);
        let saved = store.save_document("d", first, limits).unwrap();
        assert_eq!(saved.version, 4);
        let keys: Vec<&String> = saved.document.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["prompting", "look"]);
    }

    #[test]
    fn a_type_and_topic_name_one_document() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let limits = DocumentLimits::default();
        store
            .save_document("a", edit("recipe", "Quiche", json!({})), limits)
            .unwrap();
        let refused = |id: &str, document_type: &str, topic: &str, document: Value| {
            matches!(
                store.save_document(id, edit(document_type, topic, document), limits),
                Err(Error::Invalid(_))
            )
        };
        assert!(
            refused("b", "recipe", "quiche", json!({})),
            "the same topic, case aside"
        );
        assert!(!refused("b", "car", "Quiche", json!({})), "another type");
        for bad_type in ["", "Recipe", "1st", "re cipe", "re-cipe", &"x".repeat(41)] {
            assert!(refused("c", bad_type, "Pie", json!({})), "{bad_type:?}");
        }
        for bad_topic in [
            "",
            " ",
            ".hidden",
            "a/b",
            "a\\b",
            "tab\there",
            &"x".repeat(101),
            // 67 characters, but 201 bytes: longer than the sandbox keeps a folder's name
            &"語".repeat(67),
        ] {
            assert!(
                refused("c", "recipe", bad_topic, json!({})),
                "{bad_topic:?}"
            );
        }
        assert!(refused(
            "c",
            "recipe",
            "Pie",
            json!(["not", "an", "object"])
        ));
        assert!(!refused("c", "recipe", "Mustang GT (1968)", json!({})));
        assert!(!refused("d", "recipe", &"語".repeat(66), json!({})));
    }

    #[test]
    fn a_search_of_one_type_falls_back_to_any_word_within_that_type() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let limits = DocumentLimits::default();
        let doc = |id: &str, document_type: &str, topic: &str, text: &str| {
            store
                .save_document(
                    id,
                    edit(document_type, topic, json!({"notes": text})),
                    limits,
                )
                .unwrap();
        };
        doc("a", "car", "Mustang", "red paint and chrome");
        doc("b", "recipe", "Quiche", "red onion");
        // "red paint" matches the car whole; the recipe has one of the words
        let (found, total) = store
            .search_documents("red paint", Some("recipe"), 20)
            .unwrap();
        assert_eq!((found.len(), total), (1, 1));
        assert_eq!(found[0].topic, "Quiche");
    }

    #[test]
    fn a_document_is_found_by_its_words_its_aliases_and_its_topic() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let limits = DocumentLimits::default();
        let save = |id: &str, document_type: &str, topic: &str, document: Value| {
            store
                .save_document(id, edit(document_type, topic, document), limits)
                .unwrap();
        };
        save(
            "j",
            "character_bible",
            "Jenny",
            json!({"aliases": ["Jen", "the pilot"], "look": "red hair, freckles",
                   "outfits": [{"name": "flight suit"}]}),
        );
        save(
            "c",
            "character_bible",
            "Cibsalao",
            json!({"look": "silver armour"}),
        );
        save(
            "q",
            "recipe",
            "Quiche",
            json!({"steps": ["bake the crust"]}),
        );

        let topics = |query: &str, document_type: Option<&str>| -> Vec<String> {
            let (found, _) = store.search_documents(query, document_type, 10).unwrap();
            found.into_iter().map(|d| d.topic).collect()
        };
        assert_eq!(topics("freckles", None), ["Jenny"]);
        assert_eq!(topics("pilot", None), ["Jenny"], "an alias");
        assert_eq!(
            topics("fligh", None),
            ["Jenny"],
            "the start of a word, deep in the JSON"
        );
        assert_eq!(topics("cibsalao", None), ["Cibsalao"], "the topic");
        assert_eq!(
            topics("silver crust", None).len(),
            2,
            "any word, when none has them all"
        );
        assert_eq!(topics("", Some("character_bible")), ["Cibsalao", "Jenny"]);
        assert_eq!(
            topics("crust", Some("character_bible")),
            Vec::<String>::new()
        );
        assert_eq!(
            topics("\"*(", None),
            ["Cibsalao", "Jenny", "Quiche"],
            "no words: all"
        );

        let (first, total) = store.search_documents("", None, 1).unwrap();
        assert_eq!((first.len(), total), (1, 3));

        // a search reads the version in use
        let mut changed = edit("character_bible", "Jenny", json!({"look": "short hair"}));
        changed.base_version = Some(1);
        store.save_document("j", changed, limits).unwrap();
        assert!(topics("freckles", None).is_empty());

        assert!(
            store
                .document_named("character_bible", "jen")
                .unwrap()
                .is_none(),
            "the alias was in the first version only"
        );
    }

    #[test]
    fn a_document_is_found_by_its_topic_or_an_alias_and_its_anchors() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let limits = DocumentLimits::default();
        store
            .save_document(
                "j",
                edit(
                    "character_bible",
                    "Jenny",
                    json!({"aliases": ["Jen"], "anchors": ["lora:CrunchyBanana_Jenny2", "skill:Portraits"]}),
                ),
                limits,
            )
            .unwrap();
        store
            .save_document(
                "w",
                edit(
                    "style",
                    "Watercolour",
                    json!({"anchors": "lora:wet_paint_50%"}),
                ),
                limits,
            )
            .unwrap();
        assert_eq!(
            store
                .document_named("character_bible", "JENNY")
                .unwrap()
                .unwrap()
                .id,
            "j"
        );
        assert_eq!(
            store
                .document_named("character_bible", "jen")
                .unwrap()
                .unwrap()
                .id,
            "j"
        );
        assert!(store.document_named("style", "Jen").unwrap().is_none());

        let anchors: Vec<String> = store
            .anchored("lora:")
            .unwrap()
            .into_iter()
            .map(|a| format!("{} {}", a.anchor, a.topic))
            .collect();
        assert_eq!(
            anchors,
            [
                "lora:CrunchyBanana_Jenny2 Jenny",
                "lora:wet_paint_50% Watercolour"
            ]
        );
        assert!(
            store.anchored("lora:wet_paint_5%").unwrap().is_empty(),
            "% is a character"
        );
        assert_eq!(store.anchored("skill:").unwrap().len(), 1);
    }

    #[test]
    fn a_documents_files_stay_with_its_versions_and_go_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let limits = DocumentLimits::default();
        let front = store.upload("image/png", b"front").unwrap();
        let back = store.upload("image/png", b"back").unwrap();
        let mut first = edit("character_bible", "Jenny", json!({}));
        first.files = vec![file("front.png", &front), file("back.png", &back)];
        let saved = store.save_document("d", first, limits).unwrap();
        assert_eq!(saved.files[0].size, 5, "the store's size");

        // the second version drops a file: the first keeps it
        let mut second = edit("character_bible", "Jenny", json!({}));
        second.files = vec![file("front.png", &front)];
        second.base_version = Some(1);
        assert_eq!(store.save_document("d", second, limits).unwrap().version, 2);
        let long_ago = ABANDONED_AFTER + Duration::from_secs(60);
        age(&store, &back, long_ago);
        let reopened = Store::open(dir.path()).unwrap();
        assert_eq!(
            reopened.attachment(&back).unwrap().1,
            b"back",
            "version 1 names it"
        );
        assert_eq!(reopened.restore_document("d", 1).unwrap().files.len(), 2);

        reopened.delete_document("d").unwrap();
        assert!(matches!(
            reopened.attachment(&front),
            Err(Error::Missing(_))
        ));
        assert!(matches!(reopened.attachment(&back), Err(Error::Missing(_))));
        assert!(reopened.documents().unwrap().is_empty());
        assert!(
            reopened
                .search_documents("Jenny", None, 5)
                .unwrap()
                .0
                .is_empty()
        );
    }

    #[test]
    fn a_document_refuses_files_settings_dont_allow() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let small = DocumentLimits {
            files: 1,
            file_mb: 1,
            ..DocumentLimits::default()
        };
        let hash = store.upload("image/png", b"png").unwrap();
        let refused = |files: Vec<DocumentFile>| {
            let mut with = edit("character_bible", "Jenny", json!({}));
            with.files = files;
            matches!(
                store.save_document("d", with, small),
                Err(Error::Invalid(_))
            )
        };
        assert!(refused(vec![file("a.png", &hash), file("b.png", &hash)]));
        assert!(refused(vec![file("a/b.png", &hash)]));
        assert!(
            refused(vec![file("a.png", &"0".repeat(64))]),
            "not uploaded"
        );
        let big = store.upload("image/png", &vec![0; (1 << 20) + 1]).unwrap();
        assert!(refused(vec![file("big.png", &big)]));
        assert!(!refused(vec![file("a.png", &hash)]));
    }

    #[test]
    fn settings_set_the_limits_on_documents_within_bounds() {
        let limits = |settings: Value| DocumentLimits::from_settings(settings.as_object().unwrap());
        assert_eq!(
            limits(json!({})),
            DocumentLimits {
                listed: 20,
                reads: 20,
                read_chars: 12_000,
                files: 20,
                file_mb: 16,
                proposals: 50
            }
        );
        assert_eq!(
            limits(
                json!({"documentsListed": 50, "documentReads": 30, "documentsReadChars": 30_000,
                          "documentFiles": 40, "documentFileMb": 64, "documentProposals": 10})
            ),
            DocumentLimits {
                listed: 50,
                reads: 30,
                read_chars: 30_000,
                files: 40,
                file_mb: 64,
                proposals: 10
            }
        );
        assert_eq!(
            limits(
                json!({"documentsListed": 0, "documentReads": 0, "documentsReadChars": 10,
                          "documentFiles": 9999, "documentFileMb": 9999, "documentProposals": 0})
            ),
            DocumentLimits {
                listed: 1,
                reads: 1,
                read_chars: 1000,
                files: 200,
                file_mb: 100,
                proposals: 1
            }
        );
    }
}
