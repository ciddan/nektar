//! A skill read back from a zip file an export made (skill_export.rs): `skill.json`, and the
//! files it names by their paths in the zip. The skill is saved as a new one, beside the one it
//! was exported from if that is here.

use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::attachments::plain_mime;
use super::skill_export::{FORMAT, VERSION};
use super::skills::{SKILL_FILES, valid_file_name};
use super::{Error, Result, Skill, SkillFile, Store, now_ms};
use crate::zip::{ReadError, ZipEntry, read_zip};

/// `skill.json`, as far as an import reads it: the skill's id, its last edit, and each file's
/// size are left out, as the import makes them anew.
#[derive(Deserialize)]
struct Manifest {
    skill: ManifestSkill,
    #[serde(default)]
    files: Vec<ManifestFile>,
}

#[derive(Deserialize)]
struct ManifestSkill {
    name: String,
    #[serde(default)]
    description: String,
    instructions: String,
    #[serde(default)]
    document_type: Option<String>,
    #[serde(default)]
    manual: bool,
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
    /// Saves the skill a zip file holds as a new skill, with its files, and answers it. A name
    /// another skill has gets " (imported)" after it.
    pub fn import_skill(&self, zip: &[u8]) -> Result<Skill> {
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
        if manifest.files.len() > SKILL_FILES {
            return Err(Error::Invalid("A skill carries at most 10 files."));
        }
        // checked before any file is stored; saving the skill checks the rest
        if !manifest
            .files
            .iter()
            .all(|file| valid_file_name(&file.name))
        {
            return Err(Error::Invalid(
                "A file's name in skill.json can't be empty, start with a dot, hold a slash or a \
                 control character, or be longer than 100 characters.",
            ));
        }
        let mut files = Vec::with_capacity(manifest.files.len());
        for file in &manifest.files {
            let bytes = entries
                .iter()
                .find(|entry| entry.path == file.path)
                .ok_or(Error::Invalid("A file skill.json names isn't in the zip."))?
                .bytes;
            if let Some(sha256) = &file.sha256
                && !sha256.eq_ignore_ascii_case(&hex::encode(Sha256::digest(bytes)))
            {
                return Err(Error::Invalid(
                    "A file in the zip isn't the one skill.json names: its SHA-256 differs.",
                ));
            }
            let mime = file
                .mime
                .as_deref()
                .filter(|mime| plain_mime(mime))
                .unwrap_or("application/octet-stream")
                .to_ascii_lowercase();
            files.push(SkillFile {
                name: file.name.clone(),
                hash: self.upload(&mime, bytes)?,
                mime,
                size: 0,
                description: file.description.clone(),
            });
        }
        let id = format!("{}-{}", rand::random::<u32>(), rand::random::<u32>());
        // a type another skill describes stays that skill's: a type has one
        let taken = self.all_skills()?;
        let document_type = manifest.skill.document_type.filter(|wanted| {
            !taken
                .iter()
                .any(|s| s.document_type.as_deref() == Some(wanted.trim()))
        });
        self.save_skill(Skill {
            id: id.clone(),
            name: self.free_name(&manifest.skill.name)?,
            description: manifest.skill.description,
            text: manifest.skill.instructions,
            updated: now_ms(),
            files,
            document_type,
            manual: manifest.skill.manual,
        })?;
        self.skill(&id)
    }

    /// `name`, or when another skill has it, case aside, `name (imported)`, then
    /// `name (imported 2)` and on.
    fn free_name(&self, name: &str) -> Result<String> {
        let taken: Vec<String> = self
            .all_skills()?
            .iter()
            .map(|skill| skill.name.trim().to_lowercase())
            .collect();
        let is_free = |name: &str| !taken.contains(&name.trim().to_lowercase());
        if is_free(name) {
            return Ok(name.to_owned());
        }
        let base = name.trim();
        let mut candidate = format!("{base} (imported)");
        let mut n = 2;
        while !is_free(&candidate) {
            candidate = format!("{base} (imported {n})");
            n += 1;
        }
        Ok(candidate)
    }
}

/// The zip's `skill.json`, once it says it is a skill of a version this Nektar reads.
fn manifest(entries: &[ZipEntry<'_>]) -> Result<Manifest> {
    let not_a_skill = Error::Invalid("The zip has no skill.json: it isn't a Nektar skill.");
    let json = entries
        .iter()
        .find(|entry| entry.path == "skill.json")
        .ok_or(not_a_skill)?;
    let unreadable = || Error::Invalid("The zip's skill.json isn't one Nektar can read.");
    let value: Value = serde_json::from_slice(json.bytes).map_err(|_| unreadable())?;
    if value["format"] != FORMAT {
        return Err(Error::Invalid(
            "The zip's skill.json isn't a Nektar skill's.",
        ));
    }
    match value["version"].as_u64() {
        Some(version) if version == u64::from(VERSION) => {}
        Some(version) if version > u64::from(VERSION) => {
            return Err(Error::Invalid(
                "The skill was exported by a newer Nektar: update this one to import it.",
            ));
        }
        _ => return Err(unreadable()),
    }
    serde_json::from_value(value).map_err(|_| unreadable())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zip::ZipWriter;

    fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = ZipWriter::new(0);
        for (path, bytes) in entries {
            zip.add(path, bytes).unwrap();
        }
        zip.finish().unwrap()
    }

    fn refusal(store: &Store, zip: &[u8]) -> &'static str {
        match store.import_skill(zip) {
            Err(Error::Invalid(why)) => why,
            Err(error) => panic!("{error}"),
            Ok(_) => panic!("imported"),
        }
    }

    #[test]
    fn an_export_imports_as_a_new_skill_with_its_files() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let hash = store
            .upload("text/plain", b"blurry, extra fingers")
            .unwrap();
        let skill = Skill {
            id: "s".into(),
            name: "Portraits".into(),
            description: "pictures of people".into(),
            text: "Use the workflow.".into(),
            updated: 1,
            document_type: None,
            manual: false,
            files: vec![SkillFile {
                name: "a:b.txt".into(),
                hash: hash.clone(),
                mime: "text/plain".into(),
                size: 0,
                description: "what to keep out".into(),
            }],
        };
        store.save_skill(skill).unwrap();
        let zip = store.export_skill("s").unwrap().bytes;

        let first = store.import_skill(&zip).unwrap();
        assert_ne!(first.id, "s");
        assert_eq!(first.name, "Portraits (imported)");
        assert_eq!(first.description, "pictures of people");
        assert_eq!(first.text, "Use the workflow.");
        assert!(first.updated > 1, "now");
        assert_eq!(
            first.files,
            [SkillFile {
                name: "a:b.txt".into(),
                hash,
                mime: "text/plain".into(),
                size: 21,
                description: "what to keep out".into(),
            }],
            "its own name, not the zip's path"
        );
        let second = store.import_skill(&zip).unwrap();
        assert_eq!(second.name, "Portraits (imported 2)");
        assert_eq!(store.skills().unwrap().len(), 3);
    }

    /// The example skills in `skills/examples/`: each zip, as its folder packaged it.
    #[test]
    fn the_example_character_bibles_skill_imports_as_its_folder_says() {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../skills/examples/");
        let zip = std::fs::read(format!("{root}character-bibles-skill.zip")).unwrap();
        let instructions =
            std::fs::read_to_string(format!("{root}character-bibles/instructions.md")).unwrap();
        let manifest: Value = serde_json::from_str(
            &std::fs::read_to_string(format!("{root}character-bibles/manifest.json")).unwrap(),
        )
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let skill = store.import_skill(&zip).unwrap();
        assert_eq!(
            skill.text.trim(),
            instructions.trim(),
            "the zip is out of date: package skills/examples/character-bibles again with \
             skills/skill-author/files/package_skill.py"
        );
        assert_eq!(skill.name, manifest["name"]);
        assert_eq!(skill.description, manifest["description"]);
        assert_eq!(skill.document_type.as_deref(), Some("character_bible"));
        assert!(skill.manual);
    }

    #[test]
    fn a_skill_that_describes_documents_exports_and_imports_so_unless_its_type_is_taken() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let skill = Skill {
            id: "b".into(),
            name: "Bibles".into(),
            description: String::new(),
            text: "A bible has a look.".into(),
            updated: 1,
            document_type: Some("character_bible".into()),
            manual: true,
            files: Vec::new(),
        };
        store.save_skill(skill).unwrap();
        let zip = store.export_skill("b").unwrap().bytes;
        // the type stays the skill's that has it
        let taken = store.import_skill(&zip).unwrap();
        assert_eq!((taken.document_type, taken.manual), (None, true));

        let other = Store::open(dir.path().join("other").as_path()).unwrap();
        let imported = other.import_skill(&zip).unwrap();
        assert_eq!(
            (imported.document_type.as_deref(), imported.manual),
            (Some("character_bible"), true)
        );
    }

    #[test]
    fn a_zip_that_isnt_a_skill_this_nektar_reads_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let skill = |format: &str, version: u32, files: &str| {
            format!(
                r#"{{"format": "{format}", "version": {version},
                    "skill": {{"name": "S", "description": "", "instructions": "Do it."}},
                    "files": [{files}]}}"#
            )
        };
        let file = |name: &str, sha: &str| {
            format!(r#"{{"name": "{name}", "path": "files/a", "sha256": "{sha}"}}"#)
        };
        let words_sha = hex::encode(Sha256::digest(b"words"));

        assert_eq!(refusal(&store, b"not a zip"), "The file isn't a zip file.");
        let none = zip_of(&[("files/a", b"words")]);
        assert!(refusal(&store, &none).contains("no skill.json"));
        let other = zip_of(&[("skill.json", skill("other", 1, "").as_bytes())]);
        assert!(refusal(&store, &other).contains("isn't a Nektar skill's"));
        let newer = zip_of(&[("skill.json", skill(FORMAT, 2, "").as_bytes())]);
        assert!(refusal(&store, &newer).contains("newer Nektar"));
        let broken = zip_of(&[("skill.json", b"{\"format\": \"nektar-skill\"")]);
        assert!(refusal(&store, &broken).contains("isn't one Nektar can read"));
        let nameless = zip_of(&[(
            "skill.json",
            br#"{"format": "nektar-skill", "version": 1, "skill": {"instructions": ""}}"#,
        )]);
        assert!(refusal(&store, &nameless).contains("isn't one Nektar can read"));

        let missing = skill(FORMAT, 1, &file("a.txt", &words_sha));
        let missing = zip_of(&[("skill.json", missing.as_bytes())]);
        assert!(refusal(&store, &missing).contains("isn't in the zip"));
        let changed = skill(FORMAT, 1, &file("a.txt", &"0".repeat(64)));
        let changed = zip_of(&[("skill.json", changed.as_bytes()), ("files/a", b"words")]);
        assert!(refusal(&store, &changed).contains("SHA-256 differs"));
        let climbing = skill(FORMAT, 1, &file("../a.txt", &words_sha));
        let climbing = zip_of(&[("skill.json", climbing.as_bytes()), ("files/a", b"words")]);
        assert!(refusal(&store, &climbing).contains("hold a slash"));
        let eleven = vec![file("a.txt", &words_sha); 11].join(",");
        let many = zip_of(&[("skill.json", skill(FORMAT, 1, &eleven).as_bytes())]);
        assert!(refusal(&store, &many).contains("at most 10 files"));
        let twice = [file("a.txt", &words_sha), file("A.TXT", &words_sha)].join(",");
        let twice = zip_of(&[
            ("skill.json", skill(FORMAT, 1, &twice).as_bytes()),
            ("files/a", b"words"),
        ]);
        assert!(refusal(&store, &twice).contains("two files of the same name"));
        assert!(store.skills().unwrap().is_empty());

        // a file without a hash or a type is taken as it is
        let plain = skill(FORMAT, 1, r#"{"name": "a.txt", "path": "files/a"}"#);
        let plain = zip_of(&[("skill.json", plain.as_bytes()), ("files/a", b"words")]);
        let imported = store.import_skill(&plain).unwrap();
        assert_eq!(imported.name, "S");
        assert_eq!(imported.files[0].hash, words_sha);
        assert_eq!(imported.files[0].mime, "application/octet-stream");
    }
}
