//! How far a pull is: the files FastFlowLM says it will transfer, measured on disk.
//!
//! `flm pull` prints, per model it fetches (the target, and a missing base model first):
//!
//! ```text
//! [FLM]  Model: qwen3:0.6b
//! [FLM]  Name: Qwen3-0.6B-NPU2
//! [FLM]  Files to download (2.50 MB):
//!   - weights.bin (2.00 MB)
//!   - tokenizer.json (0.50 MB)
//! [FLM]  Downloading 1/2: weights.bin
//! ```
//!
//! Its own progress bar counts per file, so the bytes come from the files themselves, each
//! growing as `NAME.part` until it is renamed.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::num::count;

pub const MIB: f64 = 1024.0 * 1024.0;

/// One model's files in a pull.
#[derive(Default)]
struct Batch {
    directory: Option<PathBuf>,
    files: BTreeSet<PathBuf>,
    total: Option<u64>,
}

pub struct PullProgress {
    root: PathBuf,
    /// the tags whose files must all be announced before there is a total
    tags: Vec<String>,
    batches: BTreeMap<String, Batch>,
    /// the model the lines are about
    batch: Option<String>,
    /// the lines are the list after "Files to download"
    reading_files: bool,
}

impl PullProgress {
    pub fn new(models_dir: &Path, tags: &[String]) -> Self {
        Self {
            root: models_dir.to_owned(),
            tags: tags.to_vec(),
            batches: BTreeMap::new(),
            batch: None,
            reading_files: false,
        }
    }

    /// Reads one line of `flm pull`'s output.
    pub fn accept(&mut self, line: &str) {
        let line = strip_ansi(line);
        let line = line.trim();
        if line.is_empty() {
            return;
        }
        let text = line.strip_prefix("[FLM]").unwrap_or(line).trim();
        if self.reading_files
            && let Some(name) = listed_file(text)
        {
            self.add_file(name);
            return;
        }
        self.reading_files = false;
        if let Some(model) = text.strip_prefix("Model: ") {
            self.batches.entry(model.to_owned()).or_default();
            self.batch = Some(model.to_owned());
            return;
        }
        let Some(batch) = self.batch.as_ref().and_then(|b| self.batches.get_mut(b)) else {
            return;
        };
        if let Some(name) = text.strip_prefix("Name: ") {
            if !name.is_empty() && !name.contains(['/', '\\']) && name != "." && name != ".." {
                batch.directory = Some(self.root.join(name));
            }
        } else if let Some(megabytes) = planned_total(text) {
            // FLM labels the unit MB but divides by 1024 twice when it prints this plan.
            batch.total = Some(count((megabytes * MIB).round()));
            self.reading_files = true;
        } else if let Some(name) = transferring(text) {
            self.add_file(name);
        }
    }

    fn add_file(&mut self, name: &str) {
        let Some(batch) = self.batch.as_ref().and_then(|b| self.batches.get_mut(b)) else {
            return;
        };
        let path = Path::new(name);
        let Some(directory) = &batch.directory else {
            return;
        };
        let inside = path
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
        if !name.is_empty() && inside {
            batch.files.insert(directory.join(path));
        }
    }

    /// The bytes on disk so far, and the total when every model's plan is known.
    pub fn measure(&self) -> (u64, Option<u64>) {
        let batches: Vec<&Batch> = self
            .batches
            .values()
            .filter(|b| !b.files.is_empty())
            .collect();
        let files: BTreeSet<&PathBuf> = batches.iter().flat_map(|b| &b.files).collect();
        let done = files
            .iter()
            .map(|path| {
                let mut part = path.as_os_str().to_owned();
                part.push(".part");
                file_size(path).max(file_size(Path::new(&part)))
            })
            .sum();
        // A dependent pull can announce the base's files well before the target's.
        let announced = self
            .tags
            .iter()
            .all(|tag| self.batches.get(tag).is_some_and(|b| !b.files.is_empty()));
        if !announced {
            return (done, None);
        }
        let Some(total) = batches.iter().map(|b| b.total).sum::<Option<u64>>() else {
            return (done, None);
        };
        // A total printed to two decimals can round down by up to 0.005 MiB per batch.
        let slack = batches.len() as f64 * (MIB * 0.005 + 1.0);
        if total == 0 || done as f64 - total as f64 > slack {
            return (done, None);
        }
        (done, Some(done.max(total)))
    }
}

fn file_size(path: &Path) -> u64 {
    fs::metadata(path)
        .ok()
        .filter(fs::Metadata::is_file)
        .map_or(0, |m| m.len())
}

/// The line without terminal escapes (colors, cursor moves).
pub fn strip_ansi(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\x1b' || chars.peek() != Some(&'[') {
            out.push(c);
            continue;
        }
        // ESC [ parameters (0-?) intermediates (space-/) final (@-~)
        let mut rest = chars.clone();
        rest.next();
        while rest.peek().is_some_and(|c| ('0'..='?').contains(c)) {
            rest.next();
        }
        while rest.peek().is_some_and(|c| (' '..='/').contains(c)) {
            rest.next();
        }
        if rest.peek().is_some_and(|c| ('@'..='~').contains(c)) {
            rest.next();
            chars = rest;
        } else {
            out.push(c);
        }
    }
    out
}

/// `12` or `12.5`.
fn is_number(text: &str) -> bool {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, "1"));
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    digits(whole) && digits(fraction)
}

/// `NUMBER MB` (any whitespace between): the number.
fn megabytes(text: &str) -> Option<f64> {
    let number = text.strip_suffix("MB")?;
    let trimmed = number.trim_end();
    if trimmed.len() == number.len() || !is_number(trimmed) {
        return None;
    }
    trimmed.parse().ok()
}

/// `Files to download (2.50 MB):`
fn planned_total(text: &str) -> Option<f64> {
    megabytes(
        text.strip_prefix("Files to download (")?
            .strip_suffix("):")?,
    )
}

/// `- weights.bin (2.00 MB)`
fn listed_file(text: &str) -> Option<&str> {
    let (name, size) = text
        .strip_prefix("- ")?
        .strip_suffix(')')?
        .rsplit_once(" (")?;
    megabytes(size)?;
    (!name.is_empty()).then_some(name)
}

/// `Downloading 1/2: weights.bin`
fn transferring(text: &str) -> Option<&str> {
    let (count, name) = text.strip_prefix("Downloading ")?.split_once(": ")?;
    let (i, n) = count.split_once('/')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    (digits(i) && digits(n) && !name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TAG: &str = "llama3.2:3b";
    const MB: u64 = 1024 * 1024;

    #[test]
    fn progress_counts_the_cli_plan_and_keeps_unknown_totals_indeterminate() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("Llama-3.2-3B-NPU2");
        fs::create_dir(&models).unwrap();
        fs::write(models.join("config.json"), "{}").unwrap();
        fs::File::create(models.join("weights.bin.part"))
            .unwrap()
            .set_len(MB)
            .unwrap();
        let mut progress = PullProgress::new(dir.path(), &[TAG.to_owned()]);
        progress.accept(&format!("[FLM]  Model: {TAG}"));
        progress.accept("[FLM]  Name: Llama-3.2-3B-NPU2");
        progress.accept("\x1b[32m[FLM]  Downloading 1/2: weights.bin\x1b[0m");
        assert_eq!(progress.measure(), (MB, None));

        progress.accept("[FLM]  Files to download (2.50 MB):");
        progress.accept("  - weights.bin (2.00 MB)");
        progress.accept("  - tokenizer.json (0.50 MB)");
        assert_eq!(progress.measure(), (MB, Some(5 * MB / 2)));
    }

    #[test]
    fn a_base_model_alone_has_no_total_yet() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("Base")).unwrap();
        fs::write(dir.path().join("Base/w.bin"), [0; 10]).unwrap();
        let tags = ["target:1b".to_owned(), "base:1b".to_owned()];
        let mut progress = PullProgress::new(dir.path(), &tags);
        for line in [
            "Model: base:1b",
            "Name: Base",
            "Files to download (0.00 MB):",
            "  - w.bin (0.00 MB)",
        ] {
            progress.accept(line);
        }
        assert_eq!(progress.measure(), (10, None));
    }

    #[test]
    fn names_that_leave_the_folder_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let mut progress = PullProgress::new(dir.path(), &[TAG.to_owned()]);
        progress.accept(&format!("Model: {TAG}"));
        progress.accept("Name: ..");
        progress.accept("Downloading 1/1: w.bin");
        progress.accept("Name: Model");
        progress.accept("Downloading 1/2: ../escape.bin");
        progress.accept("Downloading 2/2: /etc/passwd");
        assert!(progress.batches[TAG].files.is_empty());
    }

    #[test]
    fn the_lines_are_read_exactly() {
        assert_eq!(planned_total("Files to download (2.50 MB):"), Some(2.5));
        assert_eq!(planned_total("Files to download (2.50MB):"), None);
        assert_eq!(listed_file("- a (b) (1 MB)"), Some("a (b)"));
        assert_eq!(listed_file("- a (1. MB)"), None);
        assert_eq!(transferring("Downloading 1/x: a"), None);
        assert_eq!(strip_ansi("\x1b[1;32mok\x1b[0m \x1bx"), "ok \x1bx");
    }
}
