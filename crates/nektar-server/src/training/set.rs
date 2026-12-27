//! A training set: the zip the user's skill makes, or one like it.
//!
//! ```text
//! ostris_config.yml
//! excluded/        pictures not to train on
//! images/          the set: each picture with its caption, <stem>.jpg and <stem>.txt
//! ```
//!
//! It may have been made anywhere, so nothing it says of itself is trusted: how much it holds is
//! counted as it is inflated, and nothing is written to a path it names.

use std::collections::HashMap;

use image::ImageFormat;

use crate::serve_settings::RunPodLimits;
use crate::zip::{Listed, ReadError, list};

const CONFIG: &str = "ostris_config.yml";
/// The most files a zip may list. How much they may hold is set in Settings.
const MAX_FILES: usize = 5000;
const MAX_CONFIG: u64 = 1 << 20;
/// How many files a problem names.
const NAMED: usize = 5;

/// What AI Toolkit trains on, by a file's ending.
const PICTURES: [&str; 4] = ["jpg", "jpeg", "png", "webp"];

/// A training set's zip, opened.
pub struct Zip<'a> {
    files: Vec<Listed<'a>>,
    /// the folder it is all in, as some tools make one: empty, or ending in `/`
    root: String,
}

/// What is sent to the pod.
#[derive(Debug)]
pub struct Set {
    /// the pictures and their captions, by the names AI Toolkit gives them
    pub files: Vec<(String, Vec<u8>)>,
    pub pictures: u32,
    /// the pictures in `excluded/`, which stay here
    pub excluded: u32,
}

impl<'a> Zip<'a> {
    pub fn open(zip: &'a [u8]) -> Result<Self, String> {
        let mut files = list(zip, MAX_FILES).map_err(|e| why(&e, "The zip"))?;
        files.retain(|file| !is_litter(&file.path));
        let root = files
            .iter()
            .filter_map(|file| file.path.strip_suffix(CONFIG))
            .filter(|root| root.is_empty() || root.ends_with('/'))
            .min_by_key(|root| root.len())
            .ok_or_else(|| format!("The zip has no {CONFIG}."))?
            .to_owned();
        Ok(Self { files, root })
    }

    pub fn config(&self) -> Result<String, String> {
        let path = format!("{}{CONFIG}", self.root);
        let file = self.files.iter().find(|file| file.path == path);
        let file = file.ok_or_else(|| format!("The zip has no {CONFIG}."))?;
        let bytes = file.read(MAX_CONFIG).map_err(|e| why(&e, CONFIG))?;
        String::from_utf8(bytes).map_err(|_| format!("{CONFIG} isn't UTF-8 text."))
    }

    /// The set, with its captions in files that end in `.{caption_ext}`: one for each picture,
    /// unless the config has a caption for those `without`. Answers all that is wrong with it.
    pub fn set(
        &self,
        caption_ext: &str,
        without: bool,
        limits: &RunPodLimits,
    ) -> Result<Set, Vec<String>> {
        let folder = format!("{}images/", self.root);
        let excluded = format!("{}excluded/", self.root);
        let mut problems = Vec::new();
        let mut files = Vec::new();
        // the names AI Toolkit gives, and whose they are
        let mut taken: HashMap<String, &str> = HashMap::new();
        let mut all: u64 = 0;
        for file in &self.files {
            let Some(name) = file.path.strip_prefix(&folder) else {
                continue;
            };
            if file.link || name.contains(['/', '\\']) {
                problems.push(format!("images/{name} isn't a plain file in images/."));
                continue;
            }
            let (_, ending) = split(name);
            let picture = is_picture(name);
            if !picture && !ending.eq_ignore_ascii_case(caption_ext) {
                continue; // nothing to AI Toolkit either
            }
            let sent = sent_as(name);
            if let Some(other) = taken.insert(sent.clone(), name) {
                problems.push(format!(
                    "images/{other} and images/{name} have the same name on the pod, {sent}."
                ));
                continue;
            }
            let left = limits.set_bytes() - all;
            let bytes = match file.read(limits.file_bytes().min(left)) {
                Ok(bytes) => bytes,
                Err(ReadError::TooLarge) if left < limits.file_bytes() => {
                    problems.push(too_large("The set", limits.set_mb));
                    break;
                }
                Err(ReadError::TooLarge) => {
                    problems.push(too_large(&format!("images/{name}"), limits.file_mb));
                    continue;
                }
                Err(error) => {
                    problems.push(why(&error, &format!("images/{name}")));
                    continue;
                }
            };
            all += bytes.len() as u64;
            if picture && !is_readable(&bytes) {
                problems.push(format!("images/{name} isn't a JPEG, PNG or WebP picture."));
            }
            files.push((sent, bytes));
        }
        let pictures: Vec<&str> = files
            .iter()
            .map(|(name, _)| name.as_str())
            .filter(|name| is_picture(name))
            .collect();
        if pictures.is_empty() && problems.is_empty() {
            problems.push("The zip has no pictures in images/.".to_owned());
        }
        if !without {
            let captioned = |picture: &&str| {
                let caption = format!("{}.{caption_ext}", split(picture).0);
                files.iter().any(|(name, bytes)| {
                    name.eq_ignore_ascii_case(&caption) && !bytes.trim_ascii().is_empty()
                })
            };
            let bare: Vec<&str> = pictures.iter().copied().filter(|p| !captioned(p)).collect();
            if !bare.is_empty() {
                problems.push(format!("No caption for {}.", some_of(&bare)));
            }
        }
        if !problems.is_empty() {
            return Err(problems);
        }
        let excluded = self.files.iter().filter(|file| {
            let name = file.path.strip_prefix(&excluded);
            name.is_some_and(is_picture)
        });
        Ok(Set {
            pictures: u32::try_from(pictures.len()).unwrap_or(u32::MAX),
            excluded: u32::try_from(excluded.count()).unwrap_or(u32::MAX),
            files,
        })
    }
}

/// What macOS and Windows leave in a zip: hidden files, and folders of them.
fn is_litter(path: &str) -> bool {
    path.split('/')
        .any(|part| part.starts_with('.') || part == "__MACOSX")
}

/// A name's stem and its ending, without the dot.
fn split(name: &str) -> (&str, &str) {
    name.rsplit_once('.').unwrap_or((name, ""))
}

fn is_picture(name: &str) -> bool {
    let (_, ending) = split(name);
    PICTURES.iter().any(|p| p.eq_ignore_ascii_case(ending))
}

fn is_readable(bytes: &[u8]) -> bool {
    matches!(
        image::guess_format(bytes),
        Ok(ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP)
    )
}

/// The name AI Toolkit's upload keeps a file under. It goes by UTF-16, as JavaScript does: a
/// character past the first 65,536 becomes two `_`.
fn sent_as(name: &str) -> String {
    name.chars()
        .map(|c| match c {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '.' | '-' => c.to_string(),
            _ => "_".repeat(c.len_utf16()),
        })
        .collect()
}

/// A few of the names, and how many more there are.
fn some_of(names: &[&str]) -> String {
    let named = names[..names.len().min(NAMED)].join(", ");
    match names.len().saturating_sub(NAMED) {
        0 => named,
        more => format!("{named} and {more} more"),
    }
}

/// That something is more than the `most` MB it may be.
pub fn too_large(what: &str, most: u32) -> String {
    format!("{what} is more than the {most} MB Settings allows, in RunPod's limits.")
}

fn why(error: &ReadError, what: &str) -> String {
    match error {
        ReadError::NotZip => format!("{what} isn't a zip file."),
        ReadError::Unsupported => {
            format!("{what} is encrypted, or packed in a way Nektar can't read.")
        }
        ReadError::Damaged => format!("{what} is damaged."),
        ReadError::TooLarge => format!("{what} holds more than Nektar takes."),
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::zip::ZipWriter;

    pub const JPEG: &[u8] = b"\xFF\xD8\xFF\xE0 a picture";

    pub fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = ZipWriter::new(0);
        for (path, bytes) in files {
            zip.add(path, bytes).unwrap();
        }
        zip.finish().unwrap()
    }

    fn set(files: &[(&str, &[u8])]) -> Result<Set, Vec<String>> {
        let mut files = files.to_vec();
        files.push((CONFIG, b"job: extension"));
        let limits = RunPodLimits {
            file_mb: 1,
            set_mb: 2,
            ..RunPodLimits::default()
        };
        Zip::open(&zip(&files)).unwrap().set("txt", false, &limits)
    }

    #[test]
    fn only_the_set_is_sent_by_the_names_the_pod_gives() {
        let zip = zip(&[
            ("mira/ostris_config.yml", b"job: extension"),
            ("mira/excluded/blurred.jpg", JPEG),
            ("mira/images/mira å-01.jpg", JPEG),
            ("mira/images/mira å-01.txt", b"mira at sea"),
            ("mira/images/notes.md", b"not for training"),
            ("__MACOSX/mira/images/._mira.jpg", b"x"),
        ]);
        let zip = Zip::open(&zip).unwrap();
        assert_eq!(zip.config().unwrap(), "job: extension");
        let set = zip.set("txt", false, &RunPodLimits::default()).unwrap();
        let names: Vec<&str> = set.files.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["mira__-01.jpg", "mira__-01.txt"]);
        assert_eq!((set.pictures, set.excluded), (1, 1));
    }

    #[test]
    fn a_set_that_would_train_badly_is_refused_with_what_is_wrong() {
        let one = |files: &[(&str, &[u8])]| set(files).unwrap_err().join(" ");
        assert_eq!(one(&[]), "The zip has no pictures in images/.");
        let bare = one(&[
            ("images/a.jpg", JPEG),
            ("images/b.jpg", JPEG),
            ("images/b.txt", b"  \n"),
            ("images/c.jpg", JPEG),
            ("images/c.txt", b"a caption"),
        ]);
        assert_eq!(bare, "No caption for a.jpg, b.jpg.");
        let same = one(&[
            ("images/a b.jpg", JPEG),
            ("images/a_b.jpg", JPEG),
            ("images/a_b.txt", b"a caption"),
        ]);
        assert!(
            same.contains("have the same name on the pod, a_b.jpg"),
            "{same}"
        );
        let fake = one(&[("images/a.jpg", b"<html>"), ("images/a.txt", b"a")]);
        assert!(fake.contains("a.jpg isn't a JPEG"), "{fake}");
        let deep = one(&[("images/more/a.jpg", JPEG)]);
        assert!(deep.contains("isn't a plain file"), "{deep}");
    }

    #[test]
    fn a_set_is_no_larger_than_settings_allows() {
        let picture = |bytes: usize| [JPEG, &vec![0; bytes]].concat();
        let (large, most) = (picture(1 << 20), picture((1 << 20) - 100));
        let caption: &[u8] = b"a caption";
        let one = set(&[("images/a.jpg", &large), ("images/a.txt", caption)]);
        assert_eq!(
            one.unwrap_err()[0],
            "images/a.jpg is more than the 1 MB Settings allows, in RunPod's limits."
        );
        let two = [("images/a.jpg", &most[..]), ("images/a.txt", caption)];
        assert_eq!(set(&two).unwrap().pictures, 1);
        let all = set(&[
            ("images/a.jpg", &most),
            ("images/b.jpg", &most),
            ("images/c.jpg", &most),
        ]);
        assert_eq!(
            all.unwrap_err()[0],
            "The set is more than the 2 MB Settings allows, in RunPod's limits."
        );
    }

    #[test]
    fn what_isnt_a_set_is_said_to_be() {
        assert_eq!(
            Zip::open(b"words").err().unwrap(),
            "The zip isn't a zip file."
        );
        let none = zip(&[("images/a.jpg", JPEG), ("my_ostris_config.yml", b"x")]);
        assert_eq!(
            Zip::open(&none).err().unwrap(),
            "The zip has no ostris_config.yml."
        );
    }
}
