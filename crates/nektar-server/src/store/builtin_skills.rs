//! The skills that come with Nektar, from `skills/` in the repository, compiled in. They are
//! listed with the user's own and load as theirs do, but can't be changed or deleted: an export
//! imported again is a copy of one's own. Settings can turn one off (`skillsOff`).
//!
//! Their files are written at start to a folder of their own, by hash, so the code that reads a
//! skill's file by its hash (the sandbox, read_skill_file, the workflows) finds them, and the
//! attachments' cleanup, which knows only the attachments table, never takes them.

use std::sync::OnceLock;

use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::{Skill, SkillFile};

/// What a built-in skill's id starts with.
pub const BUILTIN_PREFIX: &str = "builtin-";

/// Each skill's `skill.json`, `instructions.md`, and files as `skill.json` names them.
struct Source {
    manifest: &'static str,
    instructions: &'static str,
    files: &'static [(&'static str, &'static [u8])],
}

macro_rules! skill_file {
    ($skill:literal, $path:literal) => {
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../skills/",
            $skill,
            "/",
            $path
        ))
    };
}

macro_rules! skill_text {
    ($skill:literal, $path:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../skills/",
            $skill,
            "/",
            $path
        ))
    };
}

const SOURCES: &[Source] = &[Source {
    manifest: skill_text!("skill-author", "skill.json"),
    instructions: skill_text!("skill-author", "instructions.md"),
    files: &[
        (
            "reference.md",
            skill_file!("skill-author", "files/reference.md"),
        ),
        (
            "package_skill.py",
            skill_file!("skill-author", "files/package_skill.py"),
        ),
        (
            "comfyui.md",
            skill_file!("skill-author", "files/comfyui.md"),
        ),
    ],
}];

#[derive(Deserialize)]
struct Manifest {
    id: String,
    name: String,
    description: String,
    files: Vec<ManifestFile>,
}

#[derive(Deserialize)]
struct ManifestFile {
    name: String,
    description: String,
}

/// A built-in skill, and its files' bytes by hash.
pub(super) struct Builtin {
    pub(super) skill: Skill,
    pub(super) files: Vec<(String, &'static [u8])>,
}

/// The skills that come with Nektar, read once.
pub(super) fn builtins() -> &'static [Builtin] {
    static BUILTINS: OnceLock<Vec<Builtin>> = OnceLock::new();
    BUILTINS.get_or_init(|| SOURCES.iter().map(read).collect())
}

/// A built-in file's type and bytes, by its hash.
pub(super) fn builtin_file(hash: &str) -> Option<(&'static str, &'static [u8])> {
    builtins().iter().find_map(|builtin| {
        let (_, bytes) = builtin.files.iter().find(|(h, _)| h == hash)?;
        let file = builtin.skill.files.iter().find(|f| f.hash == hash)?;
        Some((mime_of(&file.name), *bytes))
    })
}

pub fn is_builtin(id: &str) -> bool {
    id.starts_with(BUILTIN_PREFIX)
}

fn read(source: &Source) -> Builtin {
    let manifest: Manifest =
        serde_json::from_str(source.manifest).expect("a built-in skill's skill.json reads");
    assert!(
        is_builtin(&manifest.id),
        "a built-in skill's id starts with {BUILTIN_PREFIX}"
    );
    let mut files = Vec::new();
    let mut skill_files = Vec::new();
    for listed in &manifest.files {
        let (_, bytes) = source
            .files
            .iter()
            .find(|(name, _)| *name == listed.name)
            .expect("each file a built-in skill.json names is compiled in");
        let hash = hex::encode(Sha256::digest(bytes));
        skill_files.push(SkillFile {
            name: listed.name.clone(),
            hash: hash.clone(),
            mime: mime_of(&listed.name).to_owned(),
            size: bytes.len() as i64,
            description: listed.description.clone(),
        });
        files.push((hash, *bytes));
    }
    Builtin {
        skill: Skill {
            id: manifest.id,
            name: manifest.name,
            description: manifest.description,
            text: source.instructions.trim().to_owned(),
            // listed before the user's own, which sort by their last edit
            updated: 0,
            files: skill_files,
            document_type: None,
            manual: false,
        },
        files,
    }
}

fn mime_of(name: &str) -> &'static str {
    match name.rsplit_once('.').map(|(_, ext)| ext) {
        Some("md") => "text/markdown",
        Some("py") => "text/x-python",
        Some("json") => "application/json",
        Some("txt") => "text/plain",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use crate::store::skills::{SKILL_FILE_DESCRIPTION, SKILL_FILES, valid_file_name};

    #[test]
    fn the_built_in_skills_read_and_keep_a_skill_s_limits() {
        for builtin in builtins() {
            let skill = &builtin.skill;
            assert!(is_builtin(&skill.id));
            assert!(!skill.name.trim().is_empty() && !skill.description.trim().is_empty());
            assert!(!skill.text.trim().is_empty());
            assert!(skill.files.len() <= SKILL_FILES);
            for file in &skill.files {
                assert!(valid_file_name(&file.name), "{}", file.name);
                assert!(!file.description.trim().is_empty(), "{}", file.name);
                assert!(file.description.chars().count() <= SKILL_FILE_DESCRIPTION);
                assert_eq!(builtin_file(&file.hash).unwrap().1.len() as i64, file.size);
            }
        }
    }

    #[test]
    fn a_built_in_skill_is_listed_and_read_but_not_changed() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let all = store.all_skills().unwrap();
        let author = all.iter().find(|s| s.id == "builtin-skill-author").unwrap();
        assert!(store.skills().unwrap().is_empty(), "not in the user's own");

        // its files are where a skill's files are read from, by hash
        let script = author
            .files
            .iter()
            .find(|f| f.name == "package_skill.py")
            .unwrap();
        let path = store.attachment_path(&script.hash).unwrap();
        assert!(
            std::fs::read(&path)
                .unwrap()
                .starts_with(b"#!/usr/bin/env python3")
        );
        let (mime, bytes) = store.attachment(&script.hash).unwrap();
        assert_eq!(mime, "text/x-python");
        assert_eq!(bytes.len() as i64, script.size);

        let mut changed = author.clone();
        changed.text = "Something else.".into();
        assert!(store.save_skill(changed).is_err());
        assert!(store.delete_skill(&author.id).is_err());
        assert_eq!(store.skill(&author.id).unwrap().text, author.text);

        // a duplicate, as the page makes one, is the user's own, its files with it
        let mut copy = author.clone();
        copy.id = "copy".into();
        copy.name = "Skill authoring (copy)".into();
        store.save_skill(copy).unwrap();
        let copy = store.skill("copy").unwrap();
        assert_eq!(copy.files.len(), author.files.len());
        assert_eq!(copy.files[1].size, script.size);
        store.delete_skill("copy").unwrap();
        assert!(path.is_file(), "the built-in's own file stays");
    }

    #[test]
    fn the_packaging_script_makes_a_zip_that_imports_and_its_export_imports_as_a_copy() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../skills/skill-author/files/package_skill.py");
        let folder = dir.path().join("film");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("instructions.md"), "Run the workflow.\n").unwrap();
        std::fs::write(
            folder.join("film.json"),
            r#"{"3": {"class_type": "SaveImage", "inputs": {}}}"#,
        )
        .unwrap();
        std::fs::write(folder.join("a:b?.txt"), "grain 0.02").unwrap();
        let out = dir.path().join("out");
        let package = || {
            std::process::Command::new("python3")
                .arg("-I")
                .arg(&script)
                .arg(&folder)
                .arg("-o")
                .arg(&out)
                .output()
                .expect("python3 runs")
        };

        // the instructions listed as a file too: refused, saying why, and nothing written
        std::fs::write(
            folder.join("manifest.json"),
            r#"{"name": "Film look", "description": "Give a picture a film look.",
                "files": [{"name": "instructions.md", "description": "How to run it."}]}"#,
        )
        .unwrap();
        let refused = package();
        assert!(!refused.status.success());
        assert!(String::from_utf8_lossy(&refused.stdout).contains("is the skill itself"));
        assert!(!out.exists());

        std::fs::write(
            folder.join("manifest.json"),
            r#"{"name": "Film look", "description": "Give a picture a film look.",
                "files": [{"name": "film.json", "description": "The workflow."},
                          {"name": "a:b?.txt", "description": "Notes."}]}"#,
        )
        .unwrap();
        let run = package();
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stdout)
        );
        let zip = std::fs::read(out.join("film-look-skill.zip")).unwrap();
        let imported = store.import_skill(&zip).unwrap();
        assert_eq!(imported.name, "Film look");
        assert_eq!(imported.text, "Run the workflow.\n");
        let names: Vec<&str> = imported.files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["film.json", "a:b?.txt"]);
        assert_eq!(imported.files[0].mime, "application/json");

        // a built-in skill's export comes back as a copy of one's own
        let export = store.export_skill("builtin-skill-author").unwrap();
        let copy = store.import_skill(&export.bytes).unwrap();
        assert_eq!(copy.name, "Skill authoring (imported)");
        assert!(!is_builtin(&copy.id));
        assert_eq!(copy.files.len(), 3);
    }
}
