//! A skill as one zip file to save or share: `skill.json`, with the skill's fields and each of
//! its files' fields, and `files/`, with the files it carries. The layout has a name and a
//! version in `skill.json`, so an import can read it back (docs/skills.md).

use serde_json::json;

use super::{Error, Result, Store};
use crate::zip::ZipWriter;

/// What `skill.json` says it is.
pub const FORMAT: &str = "nektar-skill";
/// The version of the layout: one that changes what an import must do goes up.
pub const VERSION: u32 = 1;

/// A skill exported: the zip file, and a name to save it under.
pub struct SkillExport {
    /// from the skill's name: lower case, words joined by dashes, as `portraits-skill.zip`
    pub file_name: String,
    /// the same with only ASCII letters and digits, for a client that can't take the other
    pub ascii_file_name: String,
    pub bytes: Vec<u8>,
}

impl Store {
    pub fn export_skill(&self, id: &str) -> Result<SkillExport> {
        let skill = self.skill(id)?;
        let paths = archive_paths(skill.files.iter().map(|f| f.name.as_str()));
        let mut contents = Vec::with_capacity(skill.files.len());
        for file in &skill.files {
            let (_, bytes) = self.attachment(&file.hash).map_err(|error| match error {
                Error::Missing(_) => Error::Missing("A file of the skill is missing."),
                other => other,
            })?;
            contents.push(bytes);
        }
        let files: Vec<_> = skill
            .files
            .iter()
            .zip(&paths)
            .map(|(file, path)| {
                json!({
                    "name": file.name,
                    "path": path,
                    "description": file.description,
                    "mime": file.mime,
                    "size": file.size,
                    "sha256": file.hash,
                })
            })
            .collect();
        let mut fields = json!({
            "id": skill.id,
            "name": skill.name,
            "description": skill.description,
            "instructions": skill.text,
            "updated": skill.updated,
        });
        // the two a skill has only when it describes documents, or the user alone chooses it
        if let Some(document_type) = &skill.document_type {
            fields["document_type"] = json!(document_type);
        }
        if skill.manual {
            fields["manual"] = json!(true);
        }
        let manifest = json!({
            "format": FORMAT,
            "version": VERSION,
            "skill": fields,
            "files": files,
        });
        let mut manifest = serde_json::to_vec_pretty(&manifest)?;
        manifest.push(b'\n');

        let too_large = |error| Error::Internal(Box::new(error));
        let mut zip = ZipWriter::new(skill.updated);
        zip.add("skill.json", &manifest).map_err(too_large)?;
        for (path, bytes) in paths.iter().zip(&contents) {
            zip.add(path, bytes).map_err(too_large)?;
        }
        Ok(SkillExport {
            file_name: archive_name(&skill.name, |c| c.is_alphanumeric()),
            ascii_file_name: archive_name(&skill.name, |c| c.is_ascii_alphanumeric()),
            bytes: zip.finish().map_err(too_large)?,
        })
    }
}

/// A file's name made from a title: in lower case, runs of other characters than those `keep`
/// takes as one dash, at most 60 characters. Empty when it has none to keep.
pub(super) fn slug(title: &str, keep: impl Fn(char) -> bool) -> String {
    let mut slug = String::new();
    for c in title.to_lowercase().chars() {
        if keep(c) {
            slug.push(c);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug: String = slug.chars().take(60).collect();
    slug.trim_end_matches('-').to_owned()
}

/// The name to save a skill's export under: its name's slug, then `-skill.zip`.
fn archive_name(skill: &str, keep: impl Fn(char) -> bool) -> String {
    let slug = slug(skill, keep);
    if slug.is_empty() || slug == "skill" {
        "skill.zip".into()
    } else if slug.ends_with("-skill") {
        format!("{slug}.zip")
    } else {
        format!("{slug}-skill.zip")
    }
}

/// Where each file goes in the archive, by its name: `files/` and a name that is safe to unzip
/// on any system, unique with case ignored. A later file whose name comes out as an earlier
/// one's gets a number, as `notes (2).txt`.
pub(super) fn archive_paths<'a>(names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut taken: Vec<String> = Vec::new();
    names
        .map(|name| {
            let safe = safe_name(name);
            let mut chosen = safe.clone();
            let mut n = 2;
            while taken.contains(&chosen.to_lowercase()) {
                chosen = numbered(&safe, n);
                n += 1;
            }
            taken.push(chosen.to_lowercase());
            format!("files/{chosen}")
        })
        .collect()
}

/// Names Windows keeps for devices, whatever follows a dot.
const DEVICES: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];

/// A file's name made safe to unzip anywhere: one path segment, never `.` or `..`, nothing
/// Windows refuses. The store takes only names of one segment without a leading dot
/// (`valid_file_name`); this holds even for one that isn't.
fn safe_name(name: &str) -> String {
    let mut safe: String = name
        .chars()
        .map(|c| {
            if c.is_control() || r#"/\<>:"|?*"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    // a leading dot hides a file, and `.` and `..` are folders
    if safe.starts_with('.') {
        safe.replace_range(..1, "_");
    }
    // Windows drops a trailing dot or space, which could make two names one
    let kept = safe.trim_end_matches(['.', ' ']).len();
    if kept < safe.len() {
        safe.truncate(kept);
        safe.push('_');
    }
    if safe.is_empty() {
        return "file".into();
    }
    let stem = safe
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let numbered_device = (stem.starts_with("COM") || stem.starts_with("LPT"))
        && stem.len() == 4
        && stem.as_bytes()[3].is_ascii_digit()
        && stem.as_bytes()[3] != b'0';
    if DEVICES.contains(&stem.as_str()) || numbered_device {
        safe.insert(0, '_');
    }
    safe
}

/// `name` with ` (n)` before its extension, as `notes (2).txt`.
fn numbered(name: &str, n: u32) -> String {
    match name.rfind('.') {
        Some(dot) if dot > 0 => format!("{} ({n}){}", &name[..dot], &name[dot..]),
        _ => format!("{name} ({n})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_files_name_is_made_safe_to_unzip_anywhere() {
        for (name, safe) in [
            ("portrait.json", "portrait.json"),
            ("größe – notes.txt", "größe – notes.txt"),
            ("a:b?.txt", "a_b_.txt"),
            (r#"<x>|"y"*.md"#, "_x___y__.md"),
            ("../../etc/passwd", "_._.._etc_passwd"),
            ("/abs", "_abs"),
            ("C:\\Windows", "C__Windows"),
            ("..", "__"),
            (".", "_"),
            (".hidden", "_hidden"),
            ("trailing.", "trailing_"),
            ("spaced ", "spaced_"),
            ("tab\there", "tab_here"),
            ("", "file"),
            ("CON", "_CON"),
            ("con.txt", "_con.txt"),
            ("Nul.tar.gz", "_Nul.tar.gz"),
            ("COM1.log", "_COM1.log"),
            ("lpt9", "_lpt9"),
            ("COM0.log", "COM0.log"),
            ("CONSOLE.txt", "CONSOLE.txt"),
        ] {
            assert_eq!(safe_name(name), safe, "{name:?}");
        }
    }

    #[test]
    fn files_whose_safe_names_meet_are_numbered() {
        let names = ["a:b.txt", "a?b.txt", "A_B.TXT", "notes", "notes?", "notes*"];
        assert_eq!(
            archive_paths(names.into_iter()),
            [
                "files/a_b.txt",
                "files/a_b (2).txt",
                "files/A_B (3).TXT",
                "files/notes",
                "files/notes_",
                "files/notes_ (2)",
            ]
        );
    }

    #[test]
    fn an_export_is_named_from_the_skill() {
        let unicode = |name| archive_name(name, char::is_alphanumeric);
        let ascii = |name| archive_name(name, |c: char| c.is_ascii_alphanumeric());
        assert_eq!(unicode("Image prompts"), "image-prompts-skill.zip");
        assert_eq!(unicode("  Portrait skill!"), "portrait-skill.zip");
        assert_eq!(unicode("Skill"), "skill.zip");
        assert_eq!(unicode("../.."), "skill.zip");
        assert_eq!(unicode("Größe"), "größe-skill.zip");
        assert_eq!(ascii("Größe"), "gr-e-skill.zip");
        assert_eq!(ascii("日本"), "skill.zip");
        assert_eq!(unicode(&"x".repeat(80)).len(), 60 + "-skill.zip".len());
    }
}
