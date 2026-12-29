//! Files and folders, whoever's they are: what a folder takes, a copy of one by links, and a file's
//! name and type.

use std::io;
use std::path::Path;

/// What a folder takes, its files' sizes added up, without following symbolic links.
pub fn folder_size(folder: &Path) -> u64 {
    let mut size = 0;
    let mut folders = vec![folder.to_owned()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => folders.push(entry.path()),
                Ok(kind) if kind.is_file() => size += entry.metadata().map_or(0, |m| m.len()),
                _ => {}
            }
        }
    }
    size
}

/// `to`, made with the folders and files of `from`, each file a hard link to its original, or
/// a copy where it can't be one. Symbolic links are left out: one could point anywhere on this
/// machine.
pub fn link_tree(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        let kind = entry.file_type()?;
        if kind.is_dir() {
            link_tree(&source, &target)?;
        } else if kind.is_file() && std::fs::hard_link(&source, &target).is_err() {
            std::fs::copy(&source, &target)?;
        }
    }
    Ok(())
}

/// The media type a file written in the sandbox is kept with, by its extension.
pub fn mime_for(name: &str) -> &'static str {
    let extension = name
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .unwrap_or_default();
    match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "avif" => "image/avif",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "txt" | "log" => "text/plain",
        "md" => "text/markdown",
        "csv" => "text/csv",
        "json" => "application/json",
        "html" | "htm" => "text/html",
        "xml" => "application/xml",
        "yaml" | "yml" => "application/yaml",
        "py" => "text/x-python",
        "sh" => "application/x-sh",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "zip" => "application/zip",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        _ => "application/octet-stream",
    }
}

/// The longest a file's name in `/work/in` is, in bytes: file systems take 255, and
/// [`unique_name`] may add ` (2)` and so on.
const MOST_NAME_BYTES: usize = 200;

/// The longest extension a name that's cut keeps, in bytes: a longer one is cut with the rest.
const MOST_EXTENSION_BYTES: usize = 16;

/// A file name as the code finds it: no folders, no control characters, not hidden, and no
/// longer than [`MOST_NAME_BYTES`], cut before its extension.
pub fn safe_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = base.chars().filter(|c| !c.is_control()).collect();
    // not hidden: no dot first, nor one behind spaces
    let clean = clean
        .trim_start_matches(|c: char| c == '.' || c.is_whitespace())
        .trim_end();
    if clean.is_empty() {
        return "file".to_owned();
    }
    if clean.len() <= MOST_NAME_BYTES {
        return clean.to_owned();
    }
    match clean.rsplit_once('.') {
        Some((stem, extension)) if extension.len() < MOST_EXTENSION_BYTES => {
            let stem = cut_bytes(stem, MOST_NAME_BYTES - extension.len() - 1).trim_end();
            let stem = if stem.is_empty() { "file" } else { stem };
            format!("{stem}.{extension}")
        }
        _ => cut_bytes(clean, MOST_NAME_BYTES).trim_end().to_owned(),
    }
}

/// The longest start of `text` that's at most `most` bytes, on a character's boundary.
fn cut_bytes(text: &str, most: usize) -> &str {
    let mut end = most.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// `name`, or `name (2)` and so on before its extension, whichever `taken` doesn't have.
pub fn unique_name(name: &str, taken: &[String]) -> String {
    if !taken.iter().any(|t| t == name) {
        return name.to_owned();
    }
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, format!(".{extension}")),
        _ => (name, String::new()),
    };
    (2..)
        .map(|n| format!("{stem} ({n}){extension}"))
        .find(|candidate| !taken.contains(candidate))
        .expect("a free name")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_made_safe_and_its_own() {
        assert_eq!(safe_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_name("C:\\photos\\.cat.png"), "cat.png");
        assert_eq!(safe_name("..."), "file");
        // nor hidden behind spaces, however long
        assert_eq!(safe_name(". .csv"), "csv");
        let spaced = format!(". {}.csv", " ".repeat(300));
        assert_eq!(safe_name(&spaced), "csv");
        let spaced = format!("a{}.csv", " ".repeat(300));
        assert_eq!(safe_name(&spaced), "a.csv");
        // a long name is cut in bytes, on a character's boundary, before its extension
        let long = format!("{}.csv", "中".repeat(100));
        let cut = safe_name(&long);
        assert!(cut.len() <= MOST_NAME_BYTES, "{} bytes", cut.len());
        assert!(cut.starts_with("中中") && cut.ends_with("中.csv"), "{cut}");
        assert_eq!(safe_name(&"a".repeat(300)), "a".repeat(MOST_NAME_BYTES));
        // an extension too long to keep is cut with the rest
        let odd = format!("xx.{}", "中".repeat(100));
        assert_eq!(safe_name(&odd).len(), MOST_NAME_BYTES - 2);
        assert_eq!(
            unique_name("a.png", &["a.png".into(), "a (2).png".into()]),
            "a (3).png"
        );
        assert_eq!(unique_name("README", &["README".into()]), "README (2)");
    }
}
