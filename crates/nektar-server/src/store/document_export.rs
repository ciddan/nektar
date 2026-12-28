//! A type's documents as one zip file, to move them to another Nektar or keep a copy:
//! `documents.json`, with each document's topic, JSON and files' fields, and `documents/<n>/`,
//! with the files of the n-th. Only the version in use of each goes; the store keeps the
//! history. An import saves each document as a new one, or as the new version of the one of
//! its type and topic here, whose earlier versions stay in its history.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::attachments::plain_mime;
use rusqlite::{OptionalExtension, TransactionBehavior, params};

use super::documents::{
    DocumentEdit, DocumentFile, MOST_ZIP_BYTES, valid_document_file_name, valid_topic, valid_type,
};
use super::skill_export::archive_paths;
use super::{Error, Result, Store};
use crate::page_limits::DocumentLimits;
use crate::zip::{ReadError, ZipEntry, ZipWriter, read_zip};

/// What `documents.json` says it is.
const FORMAT: &str = "nektar-documents";
/// The version of the layout: one that changes what an import must do goes up.
const VERSION: u32 = 1;

/// A type's documents exported: the zip file, and a name to save it under.
pub struct DocumentsExport {
    /// `character_bible-documents.zip`
    pub file_name: String,
    pub bytes: Vec<u8>,
}

/// What an import did.
#[derive(Serialize, Debug, PartialEq, Eq, ts_rs::TS)]
pub struct DocumentsImport {
    pub document_type: String,
    /// documents that weren't here
    pub added: usize,
    /// documents of a topic that was, saved as their new version
    pub updated: usize,
}

#[derive(Deserialize)]
struct Manifest {
    document_type: String,
    documents: Vec<ManifestDocument>,
}

#[derive(Deserialize)]
struct ManifestDocument {
    topic: String,
    document: Value,
    #[serde(default)]
    files: Vec<ManifestFile>,
}

#[derive(Deserialize)]
struct ManifestFile {
    name: String,
    path: String,
    #[serde(default)]
    description: String,
    mime: Option<String>,
    sha256: Option<String>,
}

impl Store {
    /// The documents of a type as one zip file.
    pub fn export_documents(&self, document_type: &str) -> Result<DocumentsExport> {
        let all = self.documents()?;
        let of_type: Vec<_> = all
            .iter()
            .filter(|summary| summary.document_type == document_type)
            .collect();
        if of_type.is_empty() {
            return Err(Error::Missing("There are no documents of this type."));
        }
        let too_large = |error| Error::Internal(Box::new(error));
        let mut zip = ZipWriter::new(of_type.iter().map(|s| s.updated).max().unwrap_or_default());
        let mut documents = Vec::new();
        // the files' bytes so far
        let mut held = 0;
        for (n, summary) in of_type.iter().enumerate() {
            let document = self.document(&summary.id)?;
            let paths = archive_paths(document.files.iter().map(|f| f.name.as_str()));
            let mut files = Vec::new();
            for (file, path) in document.files.iter().zip(paths) {
                let (_, bytes) = self.attachment(&file.hash).map_err(|error| match error {
                    Error::Missing(_) => Error::Missing("A file of a document is missing."),
                    other => other,
                })?;
                let path = format!("documents/{n}/{}", path.trim_start_matches("files/"));
                held += bytes.len();
                if held > MOST_ZIP_BYTES {
                    return Err(Error::Invalid(
                        "These documents' files come to more than an import takes (512 MB): \
                         export would make a zip file that couldn't be imported again.",
                    ));
                }
                zip.add(&path, &bytes).map_err(too_large)?;
                files.push(json!({
                    "name": file.name,
                    "path": path,
                    "description": file.description,
                    "mime": file.mime,
                    "size": file.size,
                    "sha256": file.hash,
                }));
            }
            documents.push(json!({
                "topic": document.topic,
                "document": document.document,
                "updated": document.updated,
                "files": files,
            }));
        }
        let manifest = json!({
            "format": FORMAT,
            "version": VERSION,
            "document_type": document_type,
            "documents": documents,
        });
        let mut manifest = serde_json::to_vec_pretty(&manifest)?;
        manifest.push(b'\n');
        zip.add("documents.json", &manifest).map_err(too_large)?;
        Ok(DocumentsExport {
            file_name: format!("{document_type}-documents.zip"),
            bytes: zip.finish().map_err(too_large)?,
        })
    }

    /// Saves the documents a zip file holds: each a new document, or the new version of the
    /// one of its type and topic here. All of them are checked before any is saved.
    pub fn import_documents(&self, zip: &[u8], limits: DocumentLimits) -> Result<DocumentsImport> {
        let entries = read_zip(zip).map_err(|error| {
            Error::Invalid(match error {
                ReadError::NotZip => "The file isn't a zip file.",
                ReadError::Unsupported => {
                    "The zip's files are compressed or encrypted. Nektar reads the zip files it \
                     exports, which aren't."
                }
                ReadError::Damaged | ReadError::TooLarge => "The zip file is damaged.",
            })
        })?;
        let manifest = manifest(&entries)?;
        if !valid_type(&manifest.document_type) {
            return Err(Error::Invalid(
                "The zip's documents.json names a type Nektar can't keep.",
            ));
        }
        check_import(&manifest, &entries, limits)?;
        // the files first: one no document saved names is swept as abandoned
        let mut edits = Vec::with_capacity(manifest.documents.len());
        for document in manifest.documents {
            let mut files = Vec::with_capacity(document.files.len());
            for file in &document.files {
                let bytes = entries
                    .iter()
                    .find(|entry| entry.path == file.path)
                    .map_or(&[][..], |entry| entry.bytes);
                let mime = file
                    .mime
                    .as_deref()
                    .filter(|mime| plain_mime(mime))
                    .unwrap_or("application/octet-stream")
                    .to_ascii_lowercase();
                files.push(DocumentFile {
                    name: file.name.clone(),
                    hash: self.upload(&mime, bytes)?,
                    mime,
                    size: 0,
                    description: file.description.clone(),
                });
            }
            edits.push(DocumentEdit {
                document_type: manifest.document_type.clone(),
                topic: document.topic,
                document: document.document,
                files,
                base_version: None,
                proposal: None,
            });
        }
        // then the documents, all or none
        let mut done = DocumentsImport {
            document_type: manifest.document_type.clone(),
            added: 0,
            updated: 0,
        };
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for mut edit in edits {
            let here: Option<(String, i64)> = tx
                .query_row(
                    "SELECT id, version FROM documents WHERE document_type = ?1 AND topic = ?2",
                    params![edit.document_type, edit.topic.trim()],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            let id = here.as_ref().map_or_else(new_id, |(id, _)| id.clone());
            edit.base_version = here.as_ref().map(|(_, version)| *version);
            Self::save_in(&tx, &id, edit, limits)?;
            if here.is_some() {
                done.updated += 1;
            } else {
                done.added += 1;
            }
        }
        tx.commit()?;
        Ok(done)
    }
}

/// An id for a new document, as the page makes them.
pub fn new_id() -> String {
    format!("{}-{}", rand::random::<u32>(), rand::random::<u32>())
}

/// The zip's `documents.json`, once it says it is documents of a version this Nektar reads.
fn manifest(entries: &[ZipEntry<'_>]) -> Result<Manifest> {
    let json = entries
        .iter()
        .find(|entry| entry.path == "documents.json")
        .ok_or(Error::Invalid(
            "The zip has no documents.json: it isn't an export of Nektar's documents.",
        ))?;
    let unreadable = || Error::Invalid("The zip's documents.json isn't one Nektar can read.");
    let value: Value = serde_json::from_slice(json.bytes).map_err(|_| unreadable())?;
    if value["format"] != FORMAT {
        return Err(Error::Invalid(
            "The zip's documents.json isn't an export of Nektar's documents.",
        ));
    }
    match value["version"].as_u64() {
        Some(version) if version == u64::from(VERSION) => {}
        Some(version) if version > u64::from(VERSION) => {
            return Err(Error::Invalid(
                "The documents were exported by a newer Nektar: update this one to import them.",
            ));
        }
        _ => return Err(unreadable()),
    }
    serde_json::from_value(value).map_err(|_| unreadable())
}

/// Why an import's documents can't be saved, if they can't: each a JSON object of a topic of
/// its own, with files the zip holds, as many and as large as Settings allow.
fn check_import(manifest: &Manifest, entries: &[ZipEntry], limits: DocumentLimits) -> Result<()> {
    let mut topics: Vec<String> = Vec::new();
    for document in &manifest.documents {
        if !document.document.is_object() {
            return Err(Error::Invalid("A document in the zip isn't a JSON object."));
        }
        if !valid_topic(document.topic.trim()) {
            return Err(Error::Invalid(
                "A topic in documents.json can't be empty, start with a dot, hold a slash or \
                 a control character, or be longer than 100 characters (200 bytes).",
            ));
        }
        let topic = document.topic.trim().to_lowercase();
        if topics.contains(&topic) {
            return Err(Error::Invalid(
                "The zip holds two documents of the same topic.",
            ));
        }
        topics.push(topic);
        if document.files.len() > limits.files {
            return Err(Error::Invalid(
                "A document in the zip carries more files than Settings allow (Documents, \
                 \"Files a document carries\").",
            ));
        }
        if !document
            .files
            .iter()
            .all(|f| valid_document_file_name(&f.name))
        {
            return Err(Error::Invalid(
                "A file's name in documents.json can't be empty, start with a dot, hold a \
                 slash or a control character, or be longer than 100 characters (200 bytes).",
            ));
        }
        for file in &document.files {
            let bytes = entries
                .iter()
                .find(|entry| entry.path == file.path)
                .ok_or(Error::Invalid(
                    "A file documents.json names isn't in the zip.",
                ))?
                .bytes;
            if i64::try_from(bytes.len()).unwrap_or(i64::MAX) > limits.file_bytes() {
                return Err(Error::Invalid(
                    "A file in the zip is larger than Settings allow (Documents, \"A file's \
                     size\").",
                ));
            }
            if let Some(sha256) = &file.sha256
                && !sha256.eq_ignore_ascii_case(&hex::encode(Sha256::digest(bytes)))
            {
                return Err(Error::Invalid(
                    "A file in the zip isn't the one documents.json names: its SHA-256 \
                     differs.",
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::documents::tests::edit;
    use super::*;

    #[test]
    fn a_types_documents_go_to_another_store_and_back_with_their_files() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let limits = DocumentLimits::default();
        let picture = store.upload("image/png", b"turnaround").unwrap();
        let mut jenny = edit("character_bible", "Jenny", json!({"look": "red hair"}));
        jenny.files = vec![DocumentFile {
            name: "turnaround.png".into(),
            hash: picture,
            mime: "image/png".into(),
            size: 0,
            description: "front, side and back".into(),
        }];
        store.save_document("j", jenny, limits).unwrap();
        store
            .save_document(
                "c",
                edit("character_bible", "Cibsalao", json!({"look": "armour"})),
                limits,
            )
            .unwrap();
        store
            .save_document("q", edit("recipe", "Quiche", json!({})), limits)
            .unwrap();

        let export = store.export_documents("character_bible").unwrap();
        assert_eq!(export.file_name, "character_bible-documents.zip");

        let elsewhere_dir = tempfile::tempdir().unwrap();
        let elsewhere = Store::open(elsewhere_dir.path()).unwrap();
        // one of them is there already, with another look: the import is its new version
        elsewhere
            .save_document(
                "x",
                edit("character_bible", "jenny", json!({"look": "grey"})),
                limits,
            )
            .unwrap();
        let done = elsewhere.import_documents(&export.bytes, limits).unwrap();
        assert_eq!(
            done,
            DocumentsImport {
                document_type: "character_bible".into(),
                added: 1,
                updated: 1
            }
        );
        let jenny = elsewhere.document("x").unwrap();
        assert_eq!(
            (jenny.version, &jenny.document["look"]),
            (2, &json!("red hair"))
        );
        assert_eq!(jenny.files[0].description, "front, side and back");
        assert_eq!(
            elsewhere.attachment(&jenny.files[0].hash).unwrap().1,
            b"turnaround"
        );
        assert_eq!(
            elsewhere.document_versions("x").unwrap()[1].document["look"],
            "grey"
        );
        assert_eq!(elsewhere.documents().unwrap().len(), 2, "no recipe");

        assert!(matches!(
            elsewhere.export_documents("recipe"),
            Err(Error::Missing(_))
        ));
        assert!(matches!(
            elsewhere.import_documents(b"not a zip", limits),
            Err(Error::Invalid(_))
        ));
    }

    /// A zip of documents as an export makes one, from its `documents.json` and files.
    fn zip_of(manifest: &Value, files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = ZipWriter::new(0);
        for (path, bytes) in files {
            zip.add(path, bytes).unwrap();
        }
        zip.add("documents.json", manifest.to_string().as_bytes())
            .unwrap();
        zip.finish().unwrap()
    }

    #[test]
    fn an_import_saves_all_its_documents_or_none() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let limits = DocumentLimits::default();
        store
            .save_document("q", edit("recipe", "Quiche", json!({"serves": 4})), limits)
            .unwrap();
        let manifest = |second: Value| {
            json!({
                "format": FORMAT,
                "version": VERSION,
                "document_type": "recipe",
                "documents": [{"topic": "Quiche", "document": {"serves": 6}}, second],
            })
        };
        let refused = [
            // a file it names isn't in the zip
            zip_of(
                &manifest(json!({"topic": "Pie", "document": {},
                    "files": [{"name": "crust.png", "path": "documents/1/crust.png"}]})),
                &[],
            ),
            // its topic isn't one
            zip_of(&manifest(json!({"topic": "a/b", "document": {}})), &[]),
            // the same topic twice
            zip_of(&manifest(json!({"topic": "quiche", "document": {}})), &[]),
            // a file larger than Settings allow
            zip_of(
                &manifest(json!({"topic": "Pie", "document": {},
                    "files": [{"name": "crust.png", "path": "documents/1/crust.png"}]})),
                &[("documents/1/crust.png", &[0; 2 << 20])],
            ),
        ];
        let small = DocumentLimits {
            file_mb: 1,
            ..limits
        };
        for zip in refused {
            assert!(matches!(
                store.import_documents(&zip, small),
                Err(Error::Invalid(_))
            ));
            // the first document wasn't saved either
            let quiche = store.document("q").unwrap();
            assert_eq!((quiche.version, &quiche.document["serves"]), (1, &json!(4)));
            assert_eq!(store.documents().unwrap().len(), 1);
        }
        let fine = zip_of(&manifest(json!({"topic": "Pie", "document": {}})), &[]);
        let done = store.import_documents(&fine, small).unwrap();
        assert_eq!((done.added, done.updated), (1, 1));
    }
}
