//! The files a proposal gives its document: those it adds or replaces, each taken from where it
//! is now, and those it removes.
//!
//! A model gets an entry wrong in ways that mean no harm, and those are read as they were meant:
//! one left blank asks for nothing, a text alone is the file's path, a file the document has may
//! be named again, and a path written as the name is a path. An entry that names no file there is
//! is refused, and the model told what a path is, and that a document needs no files.

use std::sync::Arc;

use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};

use super::args::{Args, text, trimmed_text, yes};
use super::documents::document_file;
use super::image::{find_picture, scratch_file};
use crate::App;
use crate::fs_util::mime_for;
use crate::page_limits::DocumentLimits;
use crate::store::{Document, DocumentFile};
use crate::turns::reply::Reply;
use crate::turns::request::{Picture, picture_label};

/// One of the files a proposal adds, replaces or removes.
#[derive(Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub(super) struct FileArgs {
    #[serde(deserialize_with = "text")]
    name: String,
    /// where the file is now; empty when the entry gives none
    #[serde(deserialize_with = "text")]
    path: String,
    /// none leaves that of the file it replaces
    #[serde(deserialize_with = "trimmed_text")]
    description: Option<String>,
    #[serde(deserialize_with = "yes")]
    remove: bool,
}

/// A proposal's files as a model gives them: a list of them, or one alone; each an object, or
/// only its path. None when the field isn't there at all.
pub(super) fn files_given<'de, D: Deserializer<'de>>(
    from: D,
) -> Result<Option<Vec<FileArgs>>, D::Error> {
    let one = |given: &Value| match given {
        Value::String(path) => FileArgs {
            path: path.trim().to_owned(),
            ..FileArgs::default()
        },
        _ => Args::from(given).read(),
    };
    Ok(Some(match Value::deserialize(from)? {
        Value::Array(all) => all.iter().map(one).collect(),
        alone @ Value::Object(_) => vec![one(&alone)],
        _ => Vec::new(),
    }))
}

/// Where a proposal's files are taken from.
#[derive(Clone, Copy)]
pub(super) struct From<'a> {
    pub(super) app: &'a Arc<App>,
    pub(super) reply: &'a Reply,
    pub(super) limits: DocumentLimits,
    /// the pictures in the chat
    pub(super) pictures: &'a [Picture],
}

/// The files the document would carry: those it has, with the proposal's added, replaced or
/// removed.
pub(super) async fn proposed_files(
    from: From<'_>,
    asked: &[FileArgs],
    current: Option<&Document>,
) -> Result<Vec<DocumentFile>, String> {
    let mut files: Vec<DocumentFile> = current.map(|c| c.files.clone()).unwrap_or_default();
    for entry in asked {
        let name = entry.name.as_str();
        let held = files.iter().position(|f| f.name.eq_ignore_ascii_case(name));
        let said = entry.description.as_ref().filter(|d| !d.is_empty());
        if entry.remove {
            match held {
                Some(at) => drop(files.remove(at)),
                None if name.is_empty() => {
                    return Err("a remove takes name: the name of the file to remove.".to_owned());
                }
                None => return Err(format!("the document has no file \"{name}\" to remove.")),
            }
            continue;
        }
        let mut file = if !entry.path.is_empty() {
            let mut file = file_at(from, &entry.path).await?;
            if !name.is_empty() {
                name.clone_into(&mut file.name);
            }
            file
        } else if let Some(at) = held {
            // a file the document has, named again: it stays, said anew if the entry says it
            if let Some(description) = said {
                files[at].description.clone_from(description);
            }
            continue;
        } else if name.is_empty() && said.is_none() {
            // an entry left blank asks for nothing
            continue;
        } else if name.is_empty() {
            return Err(no_file("a file is given without its path", from.pictures));
        } else {
            // the path written as the name
            match file_at(from, name).await {
                Ok(file) => file,
                Err(why) if name.contains('/') => return Err(why),
                Err(_) => {
                    let what = format!("the file \"{name}\" is given without its path");
                    return Err(no_file(&what, from.pictures));
                }
            }
        };
        let at = files
            .iter()
            .position(|f| f.name.eq_ignore_ascii_case(&file.name));
        if let Some(description) = &entry.description {
            file.description.clone_from(description);
        } else if let Some(at) = at {
            // a file replaced keeps what it was said to be
            file.description.clone_from(&files[at].description);
        }
        match at {
            Some(at) => files[at] = file,
            None => files.push(file),
        }
    }
    Ok(files)
}

/// What a model is told of an entry that gives no file there is, after `what` is wrong with it:
/// what a path is, and that a document needs no files.
fn no_file(what: &str, pictures: &[Picture]) -> String {
    let labels: Vec<String> = pictures.iter().map(|p| picture_label(&p.hash)).collect();
    let pictures = if labels.is_empty() {
        "this chat has no pictures".to_owned()
    } else {
        format!("this chat has {}", labels.join(", "))
    };
    format!(
        "{what}. Each of files is a file there is, given by path: /work/scratch/<file> for one \
         your code wrote, /work/in/documents/<type>/<topic>/<file> for a document's, or a \
         picture's label ({pictures}). With none to add, leave files out: the document is \
         proposed without them."
    )
}

/// The file a proposal's `path` names: in the chat's scratch folder, a document's, or a
/// picture in the chat by its label. One from the scratch folder is put in the store.
async fn file_at(from: From<'_>, path: &str) -> Result<DocumentFile, String> {
    let (app, given) = (from.app, &json!(path));
    let most = (from.limits.file_mb as u64) << 20;
    let scratch = scratch_file(app, &from.reply.conversation, given, Some(most)).await?;
    if let Some((shown, bytes)) = scratch {
        let name = shown.rsplit('/').next().unwrap_or_default().to_owned();
        let mime = mime_for(&name);
        let size = i64::try_from(bytes.len()).unwrap_or(i64::MAX);
        let hash = app
            .store
            .run(move |store| store.upload(mime, &bytes))
            .await
            .map_err(|error| format!("{shown} couldn't be kept: {error}"))?;
        return Ok(DocumentFile {
            name,
            hash,
            mime: mime.to_owned(),
            size,
            description: String::new(),
        });
    }
    if let Some((_, file)) = document_file(app, given).await? {
        return Ok(file);
    }
    if from.pictures.is_empty() {
        let what = format!("files can't take \"{path}\"");
        return Err(no_file(&what, from.pictures));
    }
    let picture = find_picture(from.pictures, given)?;
    let hash = picture.hash.clone();
    let (mime, bytes) = app
        .store
        .run(move |store| store.attachment(&hash))
        .await
        .map_err(|error| format!("the picture couldn't be read: {error}"))?;
    let extension = match mime.as_str() {
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        _ => "png",
    };
    let name = picture.name.clone().unwrap_or_else(|| {
        format!(
            "{}.{extension}",
            picture_label(&picture.hash).replace(' ', "-")
        )
    });
    Ok(DocumentFile {
        name,
        hash: picture.hash.clone(),
        mime,
        size: i64::try_from(bytes.len()).unwrap_or(i64::MAX),
        description: String::new(),
    })
}

/// The files `after` adds, replaces or removes against `before`, by name.
pub(super) fn changed_files(before: &[DocumentFile], after: &[DocumentFile]) -> Vec<String> {
    let named = |files: &[DocumentFile], name: &str| {
        files
            .iter()
            .find(|f| f.name.eq_ignore_ascii_case(name))
            .map(|f| (f.hash.clone(), f.description.clone()))
    };
    let mut changed: Vec<String> = Vec::new();
    for file in after.iter().chain(before) {
        let seen = changed.iter().any(|c| c.eq_ignore_ascii_case(&file.name));
        if !seen && named(before, &file.name) != named(after, &file.name) {
            changed.push(file.name.clone());
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Asked {
        #[serde(deserialize_with = "files_given")]
        files: Option<Vec<FileArgs>>,
    }

    fn given(files: Value) -> Option<Vec<FileArgs>> {
        Args::from(&json!({ "files": files })).read::<Asked>().files
    }

    fn at(path: &str) -> FileArgs {
        FileArgs {
            path: path.into(),
            ..FileArgs::default()
        }
    }

    #[test]
    fn files_are_a_list_or_one_alone_each_an_object_or_its_path() {
        let face = FileArgs {
            name: "face.png".into(),
            description: Some("her face".into()),
            ..at("picture 3f9a2c")
        };
        let whole =
            json!({"path": " picture 3f9a2c ", "name": "face.png", "description": "her face"});
        assert_eq!(given(json!([whole.clone()])), Some(vec![face]));
        assert_eq!(
            given(json!([" /work/scratch/a.png "])),
            Some(vec![at("/work/scratch/a.png")])
        );
        assert_eq!(given(whole).map(|files| files.len()), Some(1));
        // what a model fills in of a file it has none of
        let blank = json!({"path": "", "name": "", "description": "", "remove": false});
        let empty = FileArgs {
            description: Some(String::new()),
            ..FileArgs::default()
        };
        assert_eq!(given(json!([blank, null])), Some(vec![empty, at("")]));
        assert_eq!(given(json!("face.png")), Some(Vec::new()));
        assert_eq!(Args::from(&json!({})).read::<Asked>().files, None);
    }

    #[test]
    fn a_file_there_isnt_is_told_what_a_path_is() {
        let none = no_file("files can't take \"turnaround.png\"", &[]);
        assert!(
            none.starts_with("files can't take \"turnaround.png\". Each of files is"),
            "{none}"
        );
        assert!(none.contains("(this chat has no pictures)"), "{none}");
        assert!(none.ends_with("leave files out: the document is proposed without them."));
        let picture = |hash: &str| Picture {
            hash: hash.into(),
            name: None,
        };
        let some = no_file("a file", &[picture("3f9a2c77"), picture("81bb02aa")]);
        assert!(
            some.contains("(this chat has picture 3f9a2c, picture 81bb02)"),
            "{some}"
        );
    }

    #[test]
    fn the_files_a_proposal_changes_are_named() {
        let file = |name: &str, hash: &str| DocumentFile {
            name: name.into(),
            hash: hash.into(),
            mime: "image/png".into(),
            size: 1,
            description: String::new(),
        };
        let before = [
            file("face.png", "a"),
            file("old.png", "b"),
            file("same.png", "c"),
        ];
        let after = [
            file("Face.png", "d"),
            file("same.png", "c"),
            file("new.png", "e"),
        ];
        assert_eq!(
            changed_files(&before, &after),
            ["Face.png", "new.png", "old.png"]
        );
    }
}
