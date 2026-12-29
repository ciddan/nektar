//! What a run gives back: the tar nektar-run sends, and the files kept of it in the turn's folder.

use std::collections::HashMap;
use std::io;
use std::path::{Component, Path, PathBuf};

use sha2::{Digest, Sha256};

/// the most names of files left out that a run's note lists
const LEFT_OUT_NAMED: usize = 20;

/// What a run did.
#[derive(Debug)]
pub struct Run {
    /// the code's exit code; none when the server stopped it
    pub exit: Option<i32>,
    /// stopped at the time limit
    pub timed_out: bool,
    pub stdout: String,
    pub stderr: String,
    /// the turn's out folder after the run, every file
    pub files: Vec<OutFile>,
    /// what the model should know besides: files left out, and why; state lost, and which
    pub notes: Vec<String>,
}

#[derive(Debug, PartialEq)]
pub struct OutFile {
    /// its path in the out folder
    pub name: String,
    pub size: u64,
    /// new or changed by this run
    pub changed: bool,
}

/// What the model is told of the sandbox's state, by what nektar-run and the kernel said of it
/// (`state` in the tar, a line each), the sandbox having `memory` GB.
pub(super) fn state_notes(state: &str, memory: u64) -> Vec<String> {
    let mut notes = Vec::new();
    let mut figures = Vec::new();
    for line in state.lines() {
        match line {
            "python kept" => notes.push(
                "Python was interrupted at the time limit (KeyboardInterrupt): its variables and \
                 imports are kept."
                    .to_owned(),
            ),
            "python restarted" => notes.push(
                "Python didn't stop when interrupted, so it was restarted: its variables and \
                 imports are gone; the files in /work/out are kept."
                    .to_owned(),
            ),
            "python lost" => notes.push(format!(
                "Python itself stopped during the run, killed or out of memory (the sandbox has \
                 {memory} GB): its variables and imports are gone; the files in /work/out are \
                 kept. The next Python run starts afresh."
            )),
            "tmp full" => notes.push(
                "The sandbox's /tmp is full, so this run's output was lost: free space in /tmp \
                 (rm in a bash run), or run with fresh: true."
                    .to_owned(),
            ),
            "python fresh" => notes.push(
                "Python had stopped since the last run, so this run began without its \
                 variables and imports; the files in /work/out are kept."
                    .to_owned(),
            ),
            _ => {
                if let Some(name) = line.strip_prefix("figure ") {
                    figures.push(name);
                }
            }
        }
    }
    if !figures.is_empty() {
        notes.push(format!(
            "The figures left open were saved to /work/out and closed: {}.",
            figures.join(", ")
        ));
    }
    notes
}

/// The regular files of a ustar archive, by path; it ends at the first block that doesn't read.
pub(super) fn untar(mut data: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut files = Vec::new();
    while data.len() >= 512 {
        let header = &data[..512];
        if header.iter().all(|&b| b == 0) {
            break;
        }
        let field = |from: usize, to: usize| {
            let bytes = &header[from..to];
            let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
            &bytes[..end]
        };
        let size = std::str::from_utf8(field(124, 136))
            .ok()
            .and_then(|size| usize::from_str_radix(size.trim(), 8).ok());
        let Some(size) = size else { break };
        let padded = size.div_ceil(512) * 512;
        let Some(body) = data.get(512..512 + padded) else {
            break;
        };
        if matches!(header[156], b'0' | 0) {
            let name = String::from_utf8_lossy(field(0, 100));
            let prefix = String::from_utf8_lossy(field(345, 500));
            let path = if prefix.is_empty() {
                name.into_owned()
            } else {
                format!("{prefix}/{name}")
            };
            files.push((path, body[..size].to_vec()));
        }
        data = &data[512 + padded..];
    }
    files
}

/// A path in the tar's folder `folder` (out, scratch) as a path in the turn's: relative, without
/// `..`.
pub(super) fn in_folder(folder: &str, path: &str) -> Option<String> {
    let inner = path.strip_prefix(folder)?.strip_prefix('/')?;
    let parts: Vec<&str> = Path::new(inner)
        .components()
        .map(|part| match part {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .collect::<Option<_>>()?;
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Puts the out folder as the run left it in place of what it had: at most `most` files, by
/// name. Answers what was left out.
pub(super) fn keep_files(
    out: &Path,
    mut written: Vec<(String, Vec<u8>)>,
    most: usize,
) -> io::Result<Vec<String>> {
    written.sort_by(|a, b| a.0.cmp(&b.0));
    let mut notes = Vec::new();
    if written.len() > most {
        let left: Vec<String> = written.drain(most..).map(|(name, _)| name).collect();
        let mut named = left[..left.len().min(LEFT_OUT_NAMED)].join(", ");
        if left.len() > LEFT_OUT_NAMED {
            named += &format!(" and {} more", left.len() - LEFT_OUT_NAMED);
        }
        notes.push(format!("Only {most} files are kept; left out: {named}."));
    }
    // emptied, not removed: the answer's container has this folder mounted, and would keep
    // the one removed
    std::fs::create_dir_all(out)?;
    for entry in std::fs::read_dir(out)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            std::fs::remove_dir_all(entry.path())?;
        } else {
            std::fs::remove_file(entry.path())?;
        }
    }
    for (name, bytes) in written {
        let path = out.join(&name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, bytes)?;
    }
    Ok(notes)
}

/// Makes the scratch folder what the run left: the files `changed` written, and those not in
/// `all` (the paths of what it holds, each ended by a NUL, `scratch/` first) removed, with the
/// folders left empty. The folder is the conversation's, through the turn's link to it.
pub(super) fn keep_scratch(
    scratch: &Path,
    all: &[u8],
    changed: Vec<(String, Vec<u8>)>,
) -> io::Result<()> {
    let held: std::collections::HashSet<String> = all
        .split(|&b| b == 0)
        .filter_map(|name| in_folder("scratch", &String::from_utf8_lossy(name)))
        .collect();
    std::fs::create_dir_all(scratch)?;
    for (name, path) in files_in(scratch) {
        if !held.contains(&name) {
            std::fs::remove_file(path)?;
        }
    }
    remove_empty_folders(scratch);
    for (name, bytes) in changed {
        let path = scratch.join(&name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, bytes)?;
    }
    Ok(())
}

/// Removes the empty folders under `dir`, those emptied by it included; not `dir` itself.
fn remove_empty_folders(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            let path = entry.path();
            remove_empty_folders(&path);
            let _ = std::fs::remove_dir(&path);
        }
    }
}

/// Each file of the out folder, by its path in it, with a hash of its bytes.
pub(super) fn hashes(out: &Path) -> HashMap<String, Vec<u8>> {
    files_in(out)
        .into_iter()
        .filter_map(|(name, path)| {
            let bytes = std::fs::read(path).ok()?;
            Some((name, Sha256::digest(bytes).to_vec()))
        })
        .collect()
}

/// The out folder's files, and which are new or changed since `before`.
pub(super) fn listing(out: &Path, before: &HashMap<String, Vec<u8>>) -> Vec<OutFile> {
    let after = hashes(out);
    let mut files: Vec<OutFile> = files_in(out)
        .into_iter()
        .map(|(name, path)| OutFile {
            size: std::fs::metadata(path).map_or(0, |m| m.len()),
            changed: before.get(&name) != after.get(&name),
            name,
        })
        .collect();
    files.sort_by(|a, b| a.name.cmp(&b.name));
    files
}

/// The files under `dir`, by their paths in it.
fn files_in(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut found = Vec::new();
    let mut folders = vec![dir.to_owned()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => folders.push(path),
                Ok(kind) if kind.is_file() => {
                    if let Ok(name) = path.strip_prefix(dir) {
                        found.push((name.to_string_lossy().into_owned(), path));
                    }
                }
                _ => {}
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::in_folder;
    use crate::sandbox::testing::Fake;
    use crate::sandbox::{Language, Limits};

    #[test]
    fn a_path_of_the_tar_stays_in_its_folder() {
        assert_eq!(
            in_folder("out", "out/charts/a.svg").as_deref(),
            Some("charts/a.svg")
        );
        assert_eq!(
            in_folder("scratch", "scratch/crops/1.png").as_deref(),
            Some("crops/1.png")
        );
        for escaping in [
            "out/../x",
            "out//etc/passwd",
            "stdout",
            "out/",
            "out/./a",
            "outside/a",
        ] {
            assert_eq!(in_folder("out", escaping), None, "{escaping}");
        }
        assert_eq!(in_folder("scratch", "scratch-all"), None);
    }

    #[tokio::test]
    async fn output_and_files_are_kept_within_limits() {
        let fake = Fake::new().built();
        let mut folder = fake.folder(&[]);
        folder.set_limits(Limits {
            files: 20,
            ..Limits::default()
        });
        let code = "head -c 100000 /dev/zero | tr '\\0' a\n\
                    for i in $(seq 1 25); do echo $i > out/file-$(printf %02d $i).txt; done";
        let run = fake
            .sandbox
            .run(&folder, Language::Bash, code)
            .await
            .unwrap();
        assert_eq!(run.stdout.len(), 65536);
        assert_eq!(run.files.len(), 20);
        assert_eq!(run.files.last().unwrap().name, "file-20.txt");
        assert_eq!(
            run.notes,
            [
                "Only 20 files are kept; left out: file-21.txt, file-22.txt, file-23.txt, file-24.txt, file-25.txt."
            ]
        );
    }

    #[tokio::test]
    async fn a_hundred_files_are_kept_by_default_and_a_long_list_left_out_is_cut_short() {
        let fake = Fake::new().built();
        let folder = fake.folder(&[]);
        let code = "for i in $(seq 1 125); do echo $i > out/file-$(printf %03d $i).txt; done";
        let run = fake
            .sandbox
            .run(&folder, Language::Bash, code)
            .await
            .unwrap();
        assert_eq!(run.files.len(), 100);
        assert_eq!(run.files.last().unwrap().name, "file-100.txt");
        let named: Vec<String> = (101..=120).map(|i| format!("file-{i}.txt")).collect();
        assert_eq!(
            run.notes,
            [format!(
                "Only 100 files are kept; left out: {} and 5 more.",
                named.join(", ")
            )]
        );
    }
}
