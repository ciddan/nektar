//! A repository's GGUF files, grouped for picking: the quantizations of each model in it,
//! with the parts of one that is split, and a projector beside them. Nothing here asks
//! Hugging Face anything.

use serde::{Deserialize, Serialize};

use crate::llama_models;

/// A file in a repository's list.
#[derive(Debug, Clone, Deserialize)]
pub struct TreeEntry {
    #[serde(rename = "type")]
    pub kind: String,
    pub path: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub lfs: Option<Lfs>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Lfs {
    pub oid: String,
}

/// A GGUF file in a repository.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
pub struct HfFile {
    /// in the repository
    pub path: String,
    pub size: u64,
    pub sha256: Option<String>,
}

impl HfFile {
    fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }
}

/// One quantization of the model: one file, or the parts of one in several.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "HfQuantization")]
pub struct Quantization {
    /// what sets it apart from the others, such as `UD-Q4_K_XL`
    pub label: String,
    pub files: Vec<HfFile>,
    pub size: u64,
}

/// A repository's GGUF files, grouped.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "HfGrouped")]
pub struct Grouped {
    pub quantizations: Vec<Quantization>,
    /// `mmproj` files, which let a model read pictures
    pub projectors: Vec<HfFile>,
    /// draft models for speculative decoding: names with `mtp` or `draft`
    pub drafts: Vec<HfFile>,
}

/// Groups a repository's GGUF files by what their names say: projectors, drafts, and the
/// quantizations of the model, smallest first, a model in parts counted once. LoRA adapters
/// aren't models, and are left out. Quantizations of the same name in different folders are
/// told apart by their folder.
pub fn group(entries: &[TreeEntry]) -> Grouped {
    let mut projectors = Vec::new();
    let mut drafts = Vec::new();
    // by folder and stem without the part number, in the order met
    let mut quantizations: Vec<(String, Vec<HfFile>)> = Vec::new();
    for entry in entries {
        if entry.kind != "file" || !entry.path.to_ascii_lowercase().ends_with(".gguf") {
            continue;
        }
        let file = HfFile {
            path: entry.path.clone(),
            size: entry.size,
            sha256: entry.lfs.as_ref().map(|lfs| lfs.oid.to_ascii_lowercase()),
        };
        let lower = file.name().to_ascii_lowercase();
        if is_lora(&lower) {
            continue;
        }
        if lower.contains("mmproj") {
            projectors.push(file);
        } else if lower.contains("mtp") || lower.contains("draft") {
            drafts.push(file);
        } else {
            let (folder, _) = entry.path.rsplit_once('/').unwrap_or(("", ""));
            let key = format!("{folder}/{}", stem(file.name()));
            match quantizations.iter_mut().find(|(k, _)| *k == key) {
                Some((_, files)) => files.push(file),
                None => quantizations.push((key, vec![file])),
            }
        }
    }
    let stems: Vec<String> = quantizations
        .iter()
        .map(|(_, files)| stem(files[0].name()))
        .collect();
    let prefix = common_prefix(&stems);
    let mut quantizations: Vec<Quantization> = quantizations
        .into_iter()
        .zip(&stems)
        .map(|((_, mut files), stem)| {
            files.sort_by(|a, b| a.path.cmp(&b.path));
            let label = stem[prefix..].to_owned();
            Quantization {
                label: if label.is_empty() {
                    stem.clone()
                } else {
                    label
                },
                size: files.iter().map(|f| f.size).sum(),
                files,
            }
        })
        .collect();
    name_folders_of_twins(&mut quantizations);
    quantizations.sort_by_key(|q| q.size);
    for list in [&mut projectors, &mut drafts] {
        list.sort_by_key(|f| f.size);
    }
    Grouped {
        quantizations,
        projectors,
        drafts,
    }
}

/// Whether a file name (lower case) is a LoRA adapter's: `lora` as a word of it.
fn is_lora(name: &str) -> bool {
    name.split(['-', '_', '.', ' ']).any(|word| word == "lora")
}

/// Labels that more than one quantization has: those in a folder get the folder in front, as
/// `folder · label`, so each label names one quantization.
fn name_folders_of_twins(quantizations: &mut [Quantization]) {
    let labels: Vec<String> = quantizations.iter().map(|q| q.label.clone()).collect();
    for q in quantizations.iter_mut() {
        if labels.iter().filter(|label| **label == q.label).count() < 2 {
            continue;
        }
        if let Some((folder, _)) = q.files[0].path.rsplit_once('/') {
            q.label = format!("{folder} · {}", q.label);
        }
    }
}

/// A file name without `.gguf` or a split's part number.
fn stem(file_name: &str) -> String {
    let stem = file_name
        .get(..file_name.len().saturating_sub(5))
        .filter(|_| file_name.to_ascii_lowercase().ends_with(".gguf"))
        .unwrap_or(file_name);
    match stem.rsplit_once("-of-") {
        Some((rest, count)) if count.len() == 5 && count.bytes().all(|b| b.is_ascii_digit()) => {
            match rest.rsplit_once('-') {
                Some((base, part))
                    if part.len() == 5 && part.bytes().all(|b| b.is_ascii_digit()) =>
                {
                    base.to_owned()
                }
                _ => stem.to_owned(),
            }
        }
        _ => stem.to_owned(),
    }
}

/// How much of the start the names share, up to a `-`, `_` or `.` after it; 0 for one name.
fn common_prefix(names: &[String]) -> usize {
    let [first, rest @ ..] = names else { return 0 };
    if rest.is_empty() {
        return 0;
    }
    let mut length = first.len();
    for name in rest {
        length = first
            .bytes()
            .zip(name.bytes())
            .take(length)
            .take_while(|(a, b)| a == b)
            .count();
    }
    first[..length]
        .rfind(['-', '_', '.'])
        .map_or(0, |separator| separator + 1)
}

/// A repository named as `owner/name`, or by its address on Hugging Face.
pub fn repo_name(given: &str) -> Result<String, String> {
    let given = given.trim();
    let path = ["https://", "http://"]
        .iter()
        .find_map(|scheme| given.strip_prefix(scheme))
        .map_or(given, |rest| {
            rest.split_once('/').map_or("", |(_, path)| path)
        });
    let mut parts = path.trim_matches('/').split('/');
    let allowed = |part: &str| {
        !part.is_empty()
            && !part.starts_with('.')
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    match (parts.next(), parts.next()) {
        (Some(owner), Some(name)) if allowed(owner) && allowed(name) => {
            Ok(format!("{owner}/{name}"))
        }
        _ => Err(format!(
            "{given:?} isn't a Hugging Face repository: give it as owner/name, or its address."
        )),
    }
}

/// An id for a model from a repository and a quantization: `unsloth/gemma-4-26B-A4B-it-GGUF`
/// is `gemma-4-26b-a4b-it`.
pub fn suggested_id_base(repo: &str) -> String {
    let name = repo.rsplit('/').next().unwrap_or(repo);
    let lower = name.to_ascii_lowercase();
    let name = lower
        .strip_suffix("-gguf")
        .or_else(|| lower.strip_suffix("_gguf"))
        .unwrap_or(&lower);
    llama_models::id_from_name(name)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub(crate) fn entry(path: &str, size: u64) -> TreeEntry {
        TreeEntry {
            kind: "file".into(),
            path: path.into(),
            size,
            lfs: Some(Lfs {
                oid: format!("{size:064x}"),
            }),
        }
    }

    #[test]
    fn a_repository_s_files_are_grouped_by_their_names() {
        let entries = [
            entry("README.md", 10),
            entry("BF16/gemma-4-26B-A4B-it-BF16-00002-of-00002.gguf", 5),
            entry("BF16/gemma-4-26B-A4B-it-BF16-00001-of-00002.gguf", 50),
            entry("MTP/mtp-gemma-4-26B-A4B-it-Q8_0.gguf", 4),
            entry("gemma-4-26B-A4B-it-UD-Q4_K_XL.gguf", 17),
            entry("gemma-4-26B-A4B-it-Q8_0.gguf", 27),
            entry("mmproj-F32.gguf", 2),
            entry("mmproj-BF16.gguf", 1),
            entry("imatrix_unsloth.gguf_file", 1),
        ];
        let grouped = group(&entries);
        let quantizations: Vec<(&str, u64, usize)> = grouped
            .quantizations
            .iter()
            .map(|q| (q.label.as_str(), q.size, q.files.len()))
            .collect();
        assert_eq!(
            quantizations,
            [("UD-Q4_K_XL", 17, 1), ("Q8_0", 27, 1), ("BF16", 55, 2)]
        );
        assert_eq!(
            grouped.quantizations[2].files[0].path,
            "BF16/gemma-4-26B-A4B-it-BF16-00001-of-00002.gguf",
            "parts in order"
        );
        let names = |files: &[HfFile]| files.iter().map(|f| f.path.clone()).collect::<Vec<_>>();
        assert_eq!(
            names(&grouped.projectors),
            ["mmproj-BF16.gguf", "mmproj-F32.gguf"]
        );
        assert_eq!(
            names(&grouped.drafts),
            ["MTP/mtp-gemma-4-26B-A4B-it-Q8_0.gguf"]
        );
        assert_eq!(
            grouped.quantizations[0].files[0].sha256,
            Some(format!("{:064x}", 17))
        );

        // one quantization keeps its whole name
        let one = group(&[entry("Qwen3-4B-Q4_K_M.gguf", 3)]);
        assert_eq!(one.quantizations[0].label, "Qwen3-4B-Q4_K_M");
    }

    #[test]
    fn quantizations_of_one_name_in_two_folders_are_told_apart_and_lora_is_left_out() {
        // as AtomicChat/Qwen4-35B-A3B-Uncensored-GGUF has them: a second set in a folder
        let entries = [
            entry("Qwen4-35B-A3B-Uncensored-AD-Q4_K_M-00001-of-00002.gguf", 24),
            entry("Qwen4-35B-A3B-Uncensored-AD-Q4_K_M-00002-of-00002.gguf", 14),
            entry("Qwen4-35B-A3B-Uncensored-AD-IQ4_XS-00001-of-00002.gguf", 22),
            entry("Qwen4-35B-A3B-Uncensored-AD-IQ4_XS-00002-of-00002.gguf", 12),
            entry(
                "recompute-20261205/gguf/Qwen4-35B-A3B-Uncensored-AD-Q4_K_M.gguf",
                39,
            ),
            entry("Qwen4-35B-A3B-Uncensored-LoRA.gguf", 1),
            entry("recompute-20261205/Qwen4-35B-A3B-Uncensored-LoRA.gguf", 1),
            entry("mmproj-Qwen4-35B-A3B-BF16.gguf", 1),
        ];
        let grouped = group(&entries);
        let labels: Vec<&str> = grouped
            .quantizations
            .iter()
            .map(|q| q.label.as_str())
            .collect();
        assert_eq!(
            labels,
            ["IQ4_XS", "Q4_K_M", "recompute-20261205/gguf · Q4_K_M"]
        );
        assert_eq!(grouped.quantizations[1].files.len(), 2);
        assert_eq!(grouped.projectors.len(), 1);

        // a word in a name, not a part of one
        assert!(is_lora("model-lora-f16.gguf"));
        assert!(!is_lora("flora-7b-q4_k_m.gguf"));
    }

    #[test]
    fn repositories_are_named_or_given_by_address() {
        for given in [
            "unsloth/gemma-4-26B-A4B-it-GGUF",
            " https://huggingface.co/unsloth/gemma-4-26B-A4B-it-GGUF ",
            "https://huggingface.co/unsloth/gemma-4-26B-A4B-it-GGUF/tree/main/MTP",
            "https://hf.co/unsloth/gemma-4-26B-A4B-it-GGUF/",
        ] {
            assert_eq!(
                repo_name(given).unwrap(),
                "unsloth/gemma-4-26B-A4B-it-GGUF",
                "{given}"
            );
        }
        for wrong in ["gemma", "a/../b", "../x/y", "owner/na me", ""] {
            assert!(repo_name(wrong).is_err(), "{wrong}");
        }
        assert_eq!(
            suggested_id_base("unsloth/gemma-4-26B-A4B-it-GGUF"),
            "gemma-4-26b-a4b-it"
        );
    }
}
