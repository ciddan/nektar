//! Changes the model proposes to the user's documents, made only when the user approves them.
//!
//! A proposal holds the document as it would be, JSON and files, and the version it was made
//! from. Approved while that version is still the one in use, it becomes the next version.
//! Approved after the document changed, the same changes are made to the version in use: each
//! key the proposal sets or removes, and each file it adds, replaces or removes, where the
//! document hasn't changed that key or file since. Where it has, the approval is refused and
//! says which, for the user to edit the proposal instead.

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::Serialize;
use serde_json::{Map, Value};

use super::document_export::new_id;
use super::documents::{
    DocumentEdit, DocumentFile, DocumentVersion, check_files, valid_topic, valid_type,
};
use super::{Document, Error, Result, Store, now_ms};
use crate::page_limits::DocumentLimits;

/// Where a proposal is: pending until the user settles it, or a later proposal of the same
/// document in the same chat takes its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ts_rs::TS)]
#[serde(rename_all = "lowercase")]
pub enum ProposalState {
    Pending,
    Approved,
    Rejected,
    Superseded,
}

impl ProposalState {
    fn name(self) -> &'static str {
        match self {
            ProposalState::Pending => "pending",
            ProposalState::Approved => "approved",
            ProposalState::Rejected => "rejected",
            ProposalState::Superseded => "superseded",
        }
    }

    /// One the store has under a name that is none of these can't be settled any more.
    fn named(name: &str) -> Self {
        match name {
            "pending" => ProposalState::Pending,
            "approved" => ProposalState::Approved,
            "rejected" => ProposalState::Rejected,
            _ => ProposalState::Superseded,
        }
    }
}

/// A change the model proposed: the document as it would be.
#[derive(Serialize, Clone, Debug, ts_rs::TS)]
pub struct Proposal {
    pub id: String,
    pub document_type: String,
    pub topic: String,
    /// the document it changes; none for a new one
    pub document_id: Option<String>,
    /// the version it was made from
    pub base_version: Option<i64>,
    #[ts(type = "JsonObject")]
    pub document: Value,
    /// every file the document would carry; none once it is settled
    pub files: Vec<DocumentFile>,
    /// the model's reason, in a line
    pub why: String,
    pub conversation: String,
    /// the reply that proposed it, and its step there
    pub message: String,
    pub step: usize,
    pub state: ProposalState,
    /// approved: the version it made, and whether the user edited it first
    pub version: Option<i64>,
    pub edited: bool,
    pub created: i64,
    pub settled: Option<i64>,
}

/// A proposal as its card shows it: with the version it was made from, and the version in use
/// now, which differ when the document changed since.
#[derive(Serialize, Debug, ts_rs::TS)]
pub struct ProposalView {
    #[serde(flatten)]
    pub proposal: Proposal,
    /// the version it was made from, to draw what it changes
    pub before: Option<DocumentVersion>,
    /// the version in use now; none while there is no such document
    pub current_version: Option<i64>,
}

/// What approving a proposal did: the proposal as settled, and the document as saved.
#[derive(Serialize, Debug, ts_rs::TS)]
#[ts(rename = "Approval")]
pub struct ApprovedProposal {
    pub proposal: Proposal,
    pub document: Document,
}

/// What the model proposes, as the tool checked it.
#[derive(Clone, Debug)]
pub struct NewProposal {
    pub document_type: String,
    pub topic: String,
    /// the version the model made it from, none for a new document: a proposal made from one
    /// the user changed since is refused, to be made again from it
    pub base_version: Option<i64>,
    pub document: Value,
    pub files: Vec<DocumentFile>,
    pub why: String,
    pub conversation: String,
    pub message: String,
    pub step: usize,
}

/// What proposing did: the proposal, and the earlier ones of the same document it took the place
/// of, each by its reply and step, for their cards to say so.
#[derive(Debug)]
pub struct Proposed {
    pub proposal: Proposal,
    pub superseded: Vec<(String, usize)>,
}

const COLUMNS: &str = "id, document_type, topic, document_id, base_version, body, why,
     conversation, message, step, state, version, edited, created, settled";

impl Store {
    /// Keeps a proposal, pending: the document as the model would have it, checked as a save
    /// would check it. A pending proposal of the same document in the same chat is superseded.
    pub fn propose(&self, mut new: NewProposal, limits: DocumentLimits) -> Result<Proposed> {
        new.topic = new.topic.trim().to_owned();
        if !valid_type(&new.document_type) {
            return Err(Error::Invalid(
                "A document's type is a short name, as character_bible.",
            ));
        }
        if !valid_topic(&new.topic) {
            return Err(Error::Invalid(
                "A document's topic can't be empty, start with a dot, hold a slash or a control \
                 character, or be longer than 100 characters (200 bytes).",
            ));
        }
        if !new.document.is_object() {
            return Err(Error::Invalid("A document is a JSON object."));
        }
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        check_files(&tx, &mut new.files, limits)?;
        let current = Self::current(&tx, &new.document_type, &new.topic)?;
        if current.as_ref().map(|d| d.version) != new.base_version {
            return Err(Error::Invalid(
                "The document changed while this was being proposed: read it again, then \
                 propose the change to it as it is now.",
            ));
        }
        let now = now_ms();
        let earlier: Vec<(String, String, usize)> = tx
            .prepare(
                "SELECT id, message, step FROM proposals
                 WHERE state = 'pending' AND document_type = ?1 AND topic = ?2 COLLATE NOCASE
                   AND conversation = ?3",
            )?
            .query_map(
                params![new.document_type, new.topic, new.conversation],
                |row| {
                    let step: i64 = row.get(2)?;
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        usize::try_from(step).unwrap_or_default(),
                    ))
                },
            )?
            .collect::<rusqlite::Result<_>>()?;
        for (id, _, _) in &earlier {
            Self::settle(&tx, id, ProposalState::Superseded, None, false, now)?;
        }
        let id = new_id();
        tx.execute(
            "INSERT INTO proposals (id, document_type, topic, document_id, base_version, body, why,
                 conversation, message, step, state, created)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'pending', ?11)",
            params![
                id,
                new.document_type,
                current.as_ref().map_or(&new.topic, |d| &d.topic),
                current.as_ref().map(|d| &d.id),
                current.as_ref().map(|d| d.version),
                serde_json::to_string(&new.document)?,
                new.why.trim(),
                new.conversation,
                new.message,
                new.step as i64,
                now
            ],
        )?;
        let mut insert = tx.prepare(
            "INSERT INTO proposal_files (proposal_id, position, name, hash, mime, description)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        for (position, file) in new.files.iter().enumerate() {
            insert.execute(params![
                id,
                position as i64,
                file.name,
                file.hash,
                file.mime,
                file.description
            ])?;
        }
        drop(insert);
        let proposal = Self::proposal_in(&tx, &id)?.ok_or(Error::Missing("Proposal not found."))?;
        tx.commit()?;
        self.remove_files(&mut db);
        Ok(Proposed {
            proposal,
            superseded: earlier.into_iter().map(|(_, m, s)| (m, s)).collect(),
        })
    }

    /// A proposal, with what its card draws it against.
    pub fn proposal(&self, id: &str) -> Result<ProposalView> {
        let db = self.connect()?;
        let proposal = Self::proposal_in(&db, id)?.ok_or(Error::Missing("Proposal not found."))?;
        let before = match (&proposal.document_id, proposal.base_version) {
            (Some(document), Some(version)) => Self::version_in(&db, document, version)?,
            _ => None,
        };
        let current_version = match &proposal.document_id {
            Some(document) => Self::document_in(&db, document)?.map(|d| d.version),
            None => {
                Self::current(&db, &proposal.document_type, &proposal.topic)?.map(|d| d.version)
            }
        };
        Ok(ProposalView {
            proposal,
            before,
            current_version,
        })
    }

    /// The proposals waiting for the user, oldest first; or every one, latest first. Not those
    /// made in a chat in the bin, while it is there.
    pub fn proposals(&self, pending_only: bool) -> Result<Vec<Proposal>> {
        let db = self.connect()?;
        let listed = "conversation NOT IN (SELECT id FROM conversations WHERE binned IS NOT NULL)";
        let query = if pending_only {
            format!(
                "SELECT {COLUMNS} FROM proposals WHERE state = 'pending' AND {listed}
                 ORDER BY created, id"
            )
        } else {
            format!("SELECT {COLUMNS} FROM proposals WHERE {listed} ORDER BY created DESC, id")
        };
        let mut stmt = db.prepare(&query)?;
        let rows: Vec<Proposal> = stmt
            .query_map([], proposal_row)?
            .collect::<rusqlite::Result<_>>()?;
        rows.into_iter()
            .map(|mut proposal| {
                proposal.files = Self::proposal_files(&db, &proposal.id)?;
                Ok(proposal)
            })
            .collect()
    }

    /// Those of the proposals `ids` the user approved or rejected, with when.
    pub fn settled_proposals(&self, ids: &[String]) -> Result<Vec<Proposal>> {
        let db = self.connect()?;
        let mut stmt = db.prepare(&format!(
            "SELECT {COLUMNS} FROM proposals
             WHERE id = ?1 AND state IN ('approved', 'rejected') AND settled IS NOT NULL"
        ))?;
        let mut found = Vec::new();
        for id in ids {
            if let Some(proposal) = stmt.query_row([id], proposal_row).optional()? {
                found.push(proposal);
            }
        }
        Ok(found)
    }

    /// Approves a pending proposal: the document becomes as it proposes, or as the user
    /// `edited` it, as a new version. Answers the proposal as settled and the document.
    pub fn approve_proposal(
        &self,
        id: &str,
        edited: Option<(Value, Vec<DocumentFile>)>,
        limits: DocumentLimits,
    ) -> Result<ApprovedProposal> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let proposal = Self::pending_in(&tx, id)?;
        let current = match &proposal.document_id {
            Some(document) => Some(Self::document_in(&tx, document)?.ok_or(Error::Invalid(
                "The document this proposal changes was deleted since.",
            ))?),
            None => Self::current(&tx, &proposal.document_type, &proposal.topic)?,
        };
        let is_edited = edited.is_some();
        let (document, files) = match (edited, &current) {
            (Some(edited), _) => edited,
            (None, None) => (proposal.document.clone(), proposal.files.clone()),
            (None, Some(current)) if Some(current.version) == proposal.base_version => {
                (proposal.document.clone(), proposal.files.clone())
            }
            // the document changed since, or was made since: the same changes to it as it is
            (None, Some(current)) => {
                let base = match (&proposal.document_id, proposal.base_version) {
                    (Some(document), Some(version)) => Self::version_in(&tx, document, version)?,
                    _ => None,
                };
                let (base_document, base_files) = base.map_or_else(
                    || (Value::Object(Map::new()), Vec::new()),
                    |b| (b.document, b.files),
                );
                rebase(
                    (&base_document, &base_files),
                    (&proposal.document, &proposal.files),
                    (&current.document, &current.files),
                )?
            }
        };
        let document_id = current.as_ref().map_or_else(new_id, |d| d.id.clone());
        let edit = DocumentEdit {
            document_type: proposal.document_type.clone(),
            topic: current
                .as_ref()
                .map_or_else(|| proposal.topic.clone(), |d| d.topic.clone()),
            document,
            files,
            base_version: current.as_ref().map(|d| d.version),
            proposal: Some(proposal.id.clone()),
        };
        Self::save_in(&tx, &document_id, edit, limits)?;
        let saved =
            Self::document_in(&tx, &document_id)?.ok_or(Error::Missing("Document not found."))?;
        tx.execute(
            "UPDATE proposals SET document_id = ?2 WHERE id = ?1",
            params![id, document_id],
        )?;
        Self::settle(
            &tx,
            id,
            ProposalState::Approved,
            Some(saved.version),
            is_edited,
            now_ms(),
        )?;
        let settled = Self::proposal_in(&tx, id)?.ok_or(Error::Missing("Proposal not found."))?;
        tx.commit()?;
        self.remove_files(&mut db);
        Ok(ApprovedProposal {
            proposal: settled,
            document: saved,
        })
    }

    /// Rejects a pending proposal: the document stays as it is.
    pub fn reject_proposal(&self, id: &str) -> Result<Proposal> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::pending_in(&tx, id)?;
        Self::settle(&tx, id, ProposalState::Rejected, None, false, now_ms())?;
        let settled = Self::proposal_in(&tx, id)?.ok_or(Error::Missing("Proposal not found."))?;
        tx.commit()?;
        self.remove_files(&mut db);
        Ok(settled)
    }

    /// The document of a type and topic, case aside, as it is now.
    fn current(db: &Connection, document_type: &str, topic: &str) -> Result<Option<Document>> {
        let id: Option<String> = db
            .query_row(
                "SELECT id FROM documents WHERE document_type = ?1 AND topic = ?2",
                params![document_type, topic.trim()],
                |row| row.get(0),
            )
            .optional()?;
        match id {
            Some(id) => Self::document_in(db, &id),
            None => Ok(None),
        }
    }

    fn version_in(
        db: &Connection,
        document: &str,
        version: i64,
    ) -> Result<Option<DocumentVersion>> {
        let row: Option<(i64, String, Option<String>)> = db
            .query_row(
                "SELECT saved, body, proposal FROM document_versions
                 WHERE document_id = ?1 AND version = ?2",
                params![document, version],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let Some((saved, body, proposal)) = row else {
            return Ok(None);
        };
        Ok(Some(DocumentVersion {
            version,
            saved,
            document: serde_json::from_str(&body)?,
            files: Self::version_files(db, document, version)?,
            proposal,
        }))
    }

    fn proposal_in(db: &Connection, id: &str) -> Result<Option<Proposal>> {
        let found = db
            .query_row(
                &format!("SELECT {COLUMNS} FROM proposals WHERE id = ?1"),
                [id],
                proposal_row,
            )
            .optional()?;
        let Some(mut proposal) = found else {
            return Ok(None);
        };
        proposal.files = Self::proposal_files(db, id)?;
        Ok(Some(proposal))
    }

    /// A proposal waiting for the user; why it isn't, when it isn't.
    fn pending_in(db: &Connection, id: &str) -> Result<Proposal> {
        let proposal = Self::proposal_in(db, id)?.ok_or(Error::Missing("Proposal not found."))?;
        match proposal.state {
            ProposalState::Pending => Ok(proposal),
            ProposalState::Approved => Err(Error::Invalid("This proposal was approved already.")),
            ProposalState::Rejected => Err(Error::Invalid("This proposal was rejected already.")),
            ProposalState::Superseded => Err(Error::Invalid(
                "A later proposal of the same document took this one's place.",
            )),
        }
    }

    fn proposal_files(db: &Connection, id: &str) -> Result<Vec<DocumentFile>> {
        let mut stmt = db.prepare(
            "SELECT f.name, f.hash, f.mime, a.bytes, f.description
             FROM proposal_files AS f JOIN attachments AS a ON a.hash = f.hash
             WHERE f.proposal_id = ?1 ORDER BY f.position",
        )?;
        let files = stmt
            .query_map([id], |row| {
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

    /// Settles a proposal: its files go, unless a document's version or another proposal
    /// names them.
    fn settle(
        db: &Connection,
        id: &str,
        state: ProposalState,
        version: Option<i64>,
        edited: bool,
        now: i64,
    ) -> Result<()> {
        db.execute(
            "UPDATE proposals SET state = ?2, version = ?3, edited = ?4, settled = ?5
             WHERE id = ?1",
            params![id, state.name(), version, edited, now],
        )?;
        let hashes: Vec<String> = db
            .prepare("SELECT DISTINCT hash FROM proposal_files WHERE proposal_id = ?1")?
            .query_map([id], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        db.execute("DELETE FROM proposal_files WHERE proposal_id = ?1", [id])?;
        Self::queue_unused_files(db, &hashes)
    }
}

fn proposal_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Proposal> {
    let body: String = row.get(5)?;
    let step: i64 = row.get(9)?;
    Ok(Proposal {
        id: row.get(0)?,
        document_type: row.get(1)?,
        topic: row.get(2)?,
        document_id: row.get(3)?,
        base_version: row.get(4)?,
        document: serde_json::from_str(&body).unwrap_or(Value::Null),
        files: Vec::new(),
        why: row.get(6)?,
        conversation: row.get(7)?,
        message: row.get(8)?,
        step: usize::try_from(step).unwrap_or_default(),
        state: ProposalState::named(&row.get::<_, String>(10)?),
        version: row.get(11)?,
        edited: row.get(12)?,
        created: row.get(13)?,
        settled: row.get(14)?,
    })
}

/// A key's place in a document: the keys from the top down. Lists are values whole.
type Path = Vec<String>;

/// The keys `after` sets or removes against `before`, as paths say them (`$.prompting.tags`).
pub fn changed_paths(before: &Value, after: &Value) -> Vec<String> {
    let mut changes = Vec::new();
    changed_keys(before, after, &mut Vec::new(), &mut changes);
    changes.iter().map(|(path, _)| said(path)).collect()
}

/// The keys `after` sets or removes against `before`, as the deepest groups that differ: each
/// key whose value isn't the same, and isn't a group in both.
fn changed_keys(
    before: &Value,
    after: &Value,
    at: &mut Path,
    into: &mut Vec<(Path, Option<Value>)>,
) {
    match (before, after) {
        (Value::Object(b), Value::Object(a)) => {
            for (key, value) in a {
                at.push(key.clone());
                match b.get(key) {
                    Some(old) => changed_keys(old, value, at, into),
                    None => into.push((at.clone(), Some(value.clone()))),
                }
                at.pop();
            }
            for key in b.keys().filter(|key| !a.contains_key(*key)) {
                at.push(key.clone());
                into.push((at.clone(), None));
                at.pop();
            }
        }
        _ if before == after => {}
        _ => into.push((at.clone(), Some(after.clone()))),
    }
}

fn value_at<'a>(document: &'a Value, path: &[String]) -> Option<&'a Value> {
    path.iter().try_fold(document, |at, key| at.get(key))
}

/// Sets or removes the key at `path`, making the groups on the way that aren't there.
fn put_at(document: &mut Value, path: &[String], value: Option<Value>) {
    let Some((last, groups)) = path.split_last() else {
        return;
    };
    let mut at = document;
    for key in groups {
        if !at.get(key).is_some_and(Value::is_object) {
            if value.is_none() {
                return;
            }
            if let Value::Object(map) = at {
                map.insert(key.clone(), Value::Object(Map::new()));
            }
        }
        let Some(next) = at.get_mut(key) else {
            return;
        };
        at = next;
    }
    if let Value::Object(map) = at {
        match value {
            Some(value) => {
                map.insert(last.clone(), value);
            }
            None => {
                map.shift_remove(last);
            }
        }
    }
}

/// How a path is said to the user: `$.prompting.tags`.
fn said(path: &[String]) -> String {
    let mut text = String::from("$");
    for key in path {
        if key.chars().all(|c| c.is_alphanumeric() || c == '_') && !key.is_empty() {
            text.push('.');
            text.push_str(key);
        } else {
            text.push_str(&format!("[{key:?}]"));
        }
    }
    text
}

/// The changes a proposal makes to `base`, made to `current` in its place: where `current`
/// has the key or file as `base` had it, or as the proposal has it already. The document and
/// files as they come out; or, when `current` changed any of them otherwise, which.
fn rebase(
    (base, base_files): (&Value, &[DocumentFile]),
    (proposed, proposed_files): (&Value, &[DocumentFile]),
    (current, current_files): (&Value, &[DocumentFile]),
) -> Result<(Value, Vec<DocumentFile>)> {
    let mut changes = Vec::new();
    changed_keys(base, proposed, &mut Vec::new(), &mut changes);
    let mut document = current.clone();
    let mut clashes = Vec::new();
    for (path, value) in changes {
        let now = value_at(current, &path);
        if now == value.as_ref() {
            continue;
        }
        if now != value_at(base, &path) {
            clashes.push(said(&path));
            continue;
        }
        put_at(&mut document, &path, value);
    }
    let named = |files: &[DocumentFile], name: &str| {
        files
            .iter()
            .find(|f| f.name.eq_ignore_ascii_case(name))
            .cloned()
    };
    let same = |a: &Option<DocumentFile>, b: &Option<DocumentFile>| match (a, b) {
        (Some(a), Some(b)) => a.hash == b.hash && a.description == b.description,
        (None, None) => true,
        _ => false,
    };
    let mut files = current_files.to_vec();
    let names = base_files
        .iter()
        .chain(proposed_files)
        .map(|f| f.name.clone());
    let mut seen: Vec<String> = Vec::new();
    for name in names {
        if seen.iter().any(|s| s.eq_ignore_ascii_case(&name)) {
            continue;
        }
        seen.push(name.clone());
        let (was, wanted, now) = (
            named(base_files, &name),
            named(proposed_files, &name),
            named(current_files, &name),
        );
        if same(&was, &wanted) || same(&now, &wanted) {
            continue;
        }
        if !same(&now, &was) {
            clashes.push(name);
            continue;
        }
        let at = files
            .iter()
            .position(|f| f.name.eq_ignore_ascii_case(&name));
        match (wanted, at) {
            (Some(file), Some(at)) => files[at] = file,
            (Some(file), None) => files.push(file),
            (None, Some(at)) => {
                files.remove(at);
            }
            (None, None) => {}
        }
    }
    if clashes.is_empty() {
        return Ok((document, files));
    }
    Err(Error::Conflict(format!(
        "The document changed since this proposal was made, where the proposal changes it too: \
         {}. Edit it, then approve it, to choose.",
        clashes.join(", ")
    )))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::documents::tests::edit;
    use super::*;

    fn new(document_type: &str, topic: &str, document: Value, step: usize) -> NewProposal {
        NewProposal {
            document_type: document_type.into(),
            topic: topic.into(),
            base_version: None,
            document,
            files: Vec::new(),
            why: "seen in the LoRA's notes".into(),
            conversation: "c".into(),
            message: "m".into(),
            step,
        }
    }

    #[test]
    fn a_proposal_changes_nothing_until_it_is_approved() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let limits = DocumentLimits::default();
        let proposed = store
            .propose(
                new("character_bible", "Jenny", json!({"look": "red hair"}), 0),
                limits,
            )
            .unwrap();
        let id = proposed.proposal.id.clone();
        assert_eq!(proposed.proposal.state, ProposalState::Pending);
        assert!(store.documents().unwrap().is_empty(), "nothing yet");
        assert_eq!(store.proposals(true).unwrap().len(), 1);

        let ApprovedProposal {
            proposal: approved,
            document,
        } = store.approve_proposal(&id, None, limits).unwrap();
        assert_eq!(
            (approved.state, approved.version),
            (ProposalState::Approved, Some(1))
        );
        assert_eq!(document.document, json!({"look": "red hair"}));
        assert_eq!(
            store.document_versions(&document.id).unwrap()[0]
                .proposal
                .as_deref(),
            Some(id.as_str())
        );
        assert!(store.proposals(true).unwrap().is_empty());
        assert!(matches!(
            store.approve_proposal(&id, None, limits),
            Err(Error::Invalid(_))
        ));

        // a change, rejected
        let mut change = new("character_bible", "jenny", json!({"look": "blue hair"}), 1);
        assert!(
            store.propose(change.clone(), limits).is_err(),
            "made from no version, but there is one"
        );
        change.base_version = Some(1);
        let change = store.propose(change, limits).unwrap().proposal;
        assert_eq!(
            (
                change.document_id.as_deref(),
                change.base_version,
                change.topic.as_str()
            ),
            (Some(document.id.as_str()), Some(1), "Jenny")
        );
        store.reject_proposal(&change.id).unwrap();
        assert_eq!(
            store.document(&document.id).unwrap().document["look"],
            "red hair"
        );
    }

    #[test]
    fn a_later_proposal_of_the_same_document_in_a_chat_takes_the_earlier_ones_place() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let limits = DocumentLimits::default();
        let first = store
            .propose(new("recipe", "Quiche", json!({"serves": 4}), 0), limits)
            .unwrap();
        let second = store
            .propose(new("recipe", "quiche", json!({"serves": 6}), 3), limits)
            .unwrap();
        assert_eq!(second.superseded, [("m".to_owned(), 0)]);
        let first = store.proposal(&first.proposal.id).unwrap().proposal;
        assert_eq!(first.state, ProposalState::Superseded);
        // another chat's doesn't
        let mut elsewhere = new("recipe", "Quiche", json!({"serves": 8}), 0);
        elsewhere.conversation = "d".into();
        assert!(
            store
                .propose(elsewhere, limits)
                .unwrap()
                .superseded
                .is_empty()
        );
    }

    #[test]
    fn a_proposal_made_before_the_document_changed_is_made_to_it_as_it_is_where_nothing_clashes() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let limits = DocumentLimits::default();
        store
            .save_document(
                "j",
                edit(
                    "character_bible",
                    "Jenny",
                    json!({"look": "red hair", "prompting": {"tags": "1girl", "do": ["smile"]}}),
                ),
                limits,
            )
            .unwrap();
        let at = |mut proposal: NewProposal| {
            proposal.base_version = Some(1);
            proposal
        };
        let tags = store
            .propose(
                at(new(
                    "character_bible",
                    "Jenny",
                    json!({"look": "red hair", "prompting": {"tags": "1girl, freckles", "do": ["smile"]},
                           "age": 27}),
                    0,
                )),
                limits,
            )
            .unwrap()
            .proposal;
        let mut look = at(new(
            "character_bible",
            "Jenny",
            json!({"look": "auburn hair", "prompting": {"tags": "1girl", "do": ["smile"]}}),
            1,
        ));
        look.conversation = "other chat".into();
        let look = store.propose(look, limits).unwrap().proposal;

        // the user changes the look meanwhile
        let mut user = edit(
            "character_bible",
            "Jenny",
            json!({"look": "dark red hair", "prompting": {"tags": "1girl", "do": ["smile"]}}),
        );
        user.base_version = Some(1);
        store.save_document("j", user, limits).unwrap();

        let view = store.proposal(&tags.id).unwrap();
        assert_eq!(
            (view.proposal.base_version, view.current_version),
            (Some(1), Some(2))
        );
        assert_eq!(view.before.unwrap().document["look"], "red hair");
        // the tags and the age: nothing the user changed
        let ApprovedProposal { document, .. } =
            store.approve_proposal(&tags.id, None, limits).unwrap();
        assert_eq!(
            document.document,
            json!({"look": "dark red hair", "prompting": {"tags": "1girl, freckles", "do": ["smile"]},
                   "age": 27})
        );
        // the look: the user changed it too
        let refused = store.approve_proposal(&look.id, None, limits).unwrap_err();
        assert!(
            matches!(&refused, Error::Conflict(why) if why.contains("$.look")),
            "{refused:?}"
        );
        // edited by the user, it goes
        let ApprovedProposal {
            proposal: approved,
            document,
        } = store
            .approve_proposal(
                &look.id,
                Some((json!({"look": "auburn"}), Vec::new())),
                limits,
            )
            .unwrap();
        assert!(approved.edited);
        assert_eq!(document.document, json!({"look": "auburn"}));
    }

    #[test]
    fn a_proposals_files_are_kept_until_it_is_settled() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let limits = DocumentLimits::default();
        let hash = store.upload("image/png", b"face").unwrap();
        let mut proposal = new("character_bible", "Jenny", json!({}), 0);
        proposal.files = vec![DocumentFile {
            name: "face.png".into(),
            hash: hash.clone(),
            mime: "image/png".into(),
            size: 0,
            description: "her face".into(),
        }];
        let id = store.propose(proposal, limits).unwrap().proposal.id;
        assert_eq!(store.proposal(&id).unwrap().proposal.files[0].size, 4);
        let ApprovedProposal {
            proposal: approved,
            document,
        } = store.approve_proposal(&id, None, limits).unwrap();
        assert!(approved.files.is_empty(), "settled: the document has them");
        assert_eq!(document.files[0].hash, hash);
    }

    #[test]
    fn changes_are_found_by_key_and_made_where_they_are() {
        let base = json!({"a": 1, "group": {"x": 1, "y": 2}, "list": [1, 2]});
        let after = json!({"a": 1, "group": {"x": 5}, "list": [1, 2, 3], "new": true});
        let mut changes = Vec::new();
        changed_keys(&base, &after, &mut Vec::new(), &mut changes);
        let found: Vec<(String, Option<Value>)> =
            changes.iter().map(|(p, v)| (said(p), v.clone())).collect();
        assert_eq!(
            found,
            [
                ("$.group.x".to_owned(), Some(json!(5))),
                ("$.group.y".to_owned(), None),
                ("$.list".to_owned(), Some(json!([1, 2, 3]))),
                ("$.new".to_owned(), Some(json!(true))),
            ]
        );
        let mut document = json!({"a": 2});
        put_at(
            &mut document,
            &["deep".into(), "er".into()],
            Some(json!("x")),
        );
        put_at(&mut document, &["a".into()], None);
        assert_eq!(document, json!({"deep": {"er": "x"}}));
        assert_eq!(said(&["two words".into()]), "$[\"two words\"]");
    }
}
