//! A turn's folder: the originals of what was attached, and what else a run is given to read, in
//! `in`, and what the runs wrote in `out`.

use std::io;
use std::path::{Path, PathBuf};

use super::container::Container;
use super::label::label_like;
use super::{Limits, Sandbox};
use crate::fs_util::{link_tree, safe_name, unique_name};
use crate::packages::Mounts;

/// A turn's folder: the originals of what was attached in `in`, the runs' files in `out`.
/// Removed when dropped.
pub struct TurnFolder {
    pub(super) path: PathBuf,
    /// the names of the files in `in`
    files: Vec<String>,
    /// the conversation's packages, which each run is given read-only
    pub(super) packages: Mounts,
    /// what each run may take
    pub(super) limits: Limits,
    /// the answer's container, once a run started it; held while a run uses it, so the turn's
    /// runs take turns in it
    pub(super) container: tokio::sync::Mutex<Option<Container>>,
}

impl TurnFolder {
    /// The files in `/work/in`, by the names the code finds them under.
    #[cfg(test)]
    pub fn files(&self) -> &[String] {
        &self.files
    }

    pub fn out(&self) -> PathBuf {
        self.path.join("out")
    }

    /// The scratch folder: the turn's own, or a link to the conversation's ([`give_scratch`]).
    ///
    /// [`give_scratch`]: TurnFolder::give_scratch
    pub fn scratch(&self) -> PathBuf {
        self.path.join("scratch")
    }

    /// Gives the turn's folder at `path` the conversation's scratch folder, `kept`, made if it
    /// isn't there: its runs start from what it holds, and what they change goes there.
    pub fn give_scratch(path: &Path, kept: &Path) -> io::Result<()> {
        std::fs::create_dir_all(kept)?;
        let scratch = path.join("scratch");
        match std::fs::symlink_metadata(&scratch) {
            Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(&scratch)?,
            Ok(_) => std::fs::remove_file(&scratch)?,
            Err(_) => {}
        }
        std::os::unix::fs::symlink(kept, scratch)
    }

    /// Lets each run take `limits`, rather than the defaults.
    pub fn set_limits(&mut self, limits: Limits) {
        self.limits = limits;
    }

    /// The folder itself.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// How many of the originals `in` has: those the folder was made with, and those given
    /// since.
    pub fn given(&self) -> usize {
        self.files.len()
    }

    /// Gives `in` of the turn's folder at `path`, which has the first `given` of `originals`,
    /// the rest: files that came in the turn, such as the pictures it made. Answers the names of
    /// all of them, as [`Sandbox::turn_folder`] would have named them.
    pub fn give_more(
        path: &Path,
        given: usize,
        originals: &[(String, PathBuf)],
    ) -> io::Result<Vec<String>> {
        let names = in_names(originals.iter().map(|(name, _)| name.as_str()));
        for (name, (_, stored)) in names.iter().zip(originals).skip(given) {
            std::fs::copy(stored, path.join("in").join(name))?;
        }
        Ok(names)
    }

    /// Gives the runs after this the conversation's packages, as they are now.
    pub fn give_packages(&mut self, packages: Mounts) {
        self.packages = packages;
    }

    /// The folder has the originals named `names` in `in`: those answered by [`give_more`].
    ///
    /// [`give_more`]: TurnFolder::give_more
    pub fn now_has(&mut self, names: Vec<String>) {
        self.files = names;
    }

    /// Gives `in/skills` of the turn's folder at `path` the files of the skills loaded, as they
    /// were then, in place of what it had: each a skill's name, and its files' names and where
    /// the store keeps them.
    pub fn give_skills(path: &Path, skills: &[(String, Vec<(String, PathBuf)>)]) -> io::Result<()> {
        let folder = path.join("in").join(SKILLS_FOLDER);
        match std::fs::remove_dir_all(&folder) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        for (skill, files) in skills.iter().filter(|(_, files)| !files.is_empty()) {
            let dir = folder.join(safe_name(skill));
            std::fs::create_dir_all(&dir)?;
            for (name, stored) in files {
                std::fs::copy(stored, dir.join(safe_name(name)))?;
            }
        }
        Ok(())
    }
}

impl TurnFolder {
    /// Gives `in/documents` of the turn's folder at `path` the files of the documents read, as
    /// they were then, in place of what it had: each a document's type and topic, and its
    /// files' names and where the store keeps them. A topic is a folder's name already
    /// (`store::valid_topic`).
    pub fn give_documents(path: &Path, documents: &[GivenDocument]) -> io::Result<()> {
        let folder = path.join("in").join(DOCUMENTS_FOLDER);
        match std::fs::remove_dir_all(&folder) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        for (document_type, topic, files) in documents.iter().filter(|(_, _, f)| !f.is_empty()) {
            let dir = folder.join(safe_name(document_type)).join(safe_name(topic));
            std::fs::create_dir_all(&dir)?;
            for (name, stored) in files {
                std::fs::copy(stored, dir.join(safe_name(name)))?;
            }
        }
        Ok(())
    }

    /// Gives `in/repos` of the turn's folder at `path` the conversation's repositories, in
    /// place of what it had: each its folder's name and where it is kept. Their files are
    /// linked, not copied, as a repository may have thousands; the sandbox sees them read-only.
    pub fn give_repos(path: &Path, repos: &[(String, PathBuf)]) -> io::Result<()> {
        let folder = path.join("in").join(REPOS_FOLDER);
        match std::fs::remove_dir_all(&folder) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        for (name, kept) in repos {
            link_tree(kept, &folder.join(name))?;
        }
        // a hard link keeps its file's label, which the answer's container, running already,
        // would be refused
        label_like(&path.join("in"), &folder);
        Ok(())
    }
}

impl Drop for TurnFolder {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.path)
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(target: crate::telemetry::LOCAL, "could not remove {}: {error}", self.path.display());
        }
    }
}

/// The names the attached files `names` have in `/work/in`, in their order: each made safe, and
/// each its own.
pub fn in_names<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    // the folders of the skills' files, the documents' and the repositories are taken
    let mut taken: Vec<String> = vec![
        SKILLS_FOLDER.to_owned(),
        DOCUMENTS_FOLDER.to_owned(),
        REPOS_FOLDER.to_owned(),
    ];
    for name in names {
        let name = unique_name(&safe_name(name), &taken);
        taken.push(name);
    }
    taken.split_off(3)
}

/// The folder in `/work/in` that holds the files of the skills loaded, each skill's in a folder
/// of its name ([`safe_name`]).
pub const SKILLS_FOLDER: &str = "skills";

/// A document read, as the sandbox is given it: its type, its topic, and its files' names and
/// where the store keeps them.
pub type GivenDocument = (String, String, Vec<(String, PathBuf)>);

/// The folder in `/work/in` that holds the files of the documents the answer read, each in
/// `<type>/<topic>/`.
pub const DOCUMENTS_FOLDER: &str = "documents";

/// The folder in `/work/in` that holds the git repositories the conversation cloned
/// (repos.rs), each in a folder of its own.
pub const REPOS_FOLDER: &str = "repos";

impl Sandbox {
    /// A folder for turn `turn`, with copies of `originals` (each a name and the stored file)
    /// in `in`, each under a name of its own.
    pub fn turn_folder(
        &self,
        turn: &str,
        originals: &[(String, PathBuf)],
    ) -> io::Result<TurnFolder> {
        if !crate::chat_folders::is_id(turn) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid turn id",
            ));
        }
        let path = self.root.join(turn);
        if path.exists() {
            std::fs::remove_dir_all(&path)?;
        }
        std::fs::create_dir_all(path.join("in"))?;
        std::fs::create_dir_all(path.join("out"))?;
        std::fs::create_dir_all(path.join("scratch"))?;
        let names = in_names(originals.iter().map(|(name, _)| name.as_str()));
        let folder = TurnFolder {
            path,
            files: names,
            packages: Mounts::default(),
            limits: Limits::default(),
            container: tokio::sync::Mutex::default(),
        };
        for (name, (_, stored)) in folder.files.iter().zip(originals) {
            // a copy, which btrfs and XFS make without copying the bytes
            std::fs::copy(stored, folder.path.join("in").join(name))?;
        }
        Ok(folder)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::sandbox::Language;
    use crate::sandbox::testing::Fake;

    #[tokio::test]
    async fn packages_installed_during_the_answer_are_found_by_its_next_runs() {
        let fake = Fake::new().built();
        let mut folder = fake.folder(&[]);
        let packages = fake.dir.path().join("packages/chat");
        folder.give_packages(Mounts {
            folder: Some(packages.clone()),
            env: Vec::new(),
        });
        let run = |folder, code: &'static str| fake.sandbox.run(folder, Language::Python, code);
        let before = run(&folder, "import greet").await.unwrap();
        assert!(before.stderr.contains("ModuleNotFoundError"), "{before:?}");
        assert!(packages.is_dir(), "made for the mount");
        assert!(
            fake.log()
                .contains(&format!("-v {}:/work/.packages:ro,z", packages.display()))
        );

        // installed as packages.rs does: the set made aside, then renamed into place
        let install = |module: &str| {
            let staging = packages.join(".installing-python");
            fs::create_dir_all(&staging).unwrap();
            fs::write(
                staging.join(format!("{module}.py")),
                format!("NAME = '{module}'\n"),
            )
            .unwrap();
            let set = packages.join("python");
            if set.exists() {
                fs::remove_dir_all(&set).unwrap();
            }
            fs::rename(&staging, &set).unwrap();
        };
        install("greet");
        let first = run(&folder, "import greet\ngreet.NAME").await.unwrap();
        assert_eq!(first.stdout, "'greet'\n", "{first:?}");
        // and installed again, in place of that
        install("hello");
        let second = run(&folder, "import hello\nhello.NAME").await.unwrap();
        assert_eq!(second.stdout, "'hello'\n", "{second:?}");
        // the shell's runs find them too
        let shell = fake
            .sandbox
            .run(
                &folder,
                Language::Bash,
                "ls \"${NEKTAR_WORK:-/work}/python-packages\"",
            )
            .await
            .unwrap();
        assert_eq!(shell.stdout, "hello.py\n", "{shell:?}");
        assert_eq!(fake.started(), 1);
    }

    #[test]
    fn an_attached_file_never_takes_the_skills_or_the_repositories_folder() {
        assert_eq!(
            in_names(["skills", "documents", "repos", "a.txt"]),
            ["skills (2)", "documents (2)", "repos (2)", "a.txt"]
        );
    }

    #[test]
    fn a_turn_is_given_the_repositories_without_their_symbolic_links() {
        let fake = Fake::new();
        let folder = fake.folder(&[]);
        let kept = fake.dir.path().join("kept/tools");
        fs::create_dir_all(kept.join("src")).unwrap();
        fs::write(kept.join("src/main.py"), "print(1)").unwrap();
        std::os::unix::fs::symlink("/etc/passwd", kept.join("passwd")).unwrap();
        let repos = [("tools".to_owned(), kept.clone())];
        TurnFolder::give_repos(folder.path(), &repos).unwrap();
        let given = folder.path().join("in/repos/tools");
        assert_eq!(
            fs::read_to_string(given.join("src/main.py")).unwrap(),
            "print(1)"
        );
        assert!(fs::symlink_metadata(given.join("passwd")).is_err());
        // given again, in place of what it had: a repository no longer kept goes
        TurnFolder::give_repos(folder.path(), &[]).unwrap();
        assert!(!folder.path().join("in/repos").exists());
        assert!(kept.join("src/main.py").exists());
    }
}
