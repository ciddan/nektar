//! The view tool: the model looks at a picture in the sandbox, one its code wrote to `/work/out`
//! or `/work/scratch`, or one of the conversation's files in `/work/in`, to check it before it goes on: a crop before
//! it hands it to a workflow, a chart before it answers. The picture goes to the model in the
//! message after the round's results, scaled as an attached picture is, and stays there for the
//! answer's later rounds; it isn't one of the reply's pictures, and later answers aren't shown it
//! again. The reply's step names it, with the file where the store has it.

use std::io::Cursor;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::{ImageFormat, ImageReader};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::Call;
use super::code::{self, Coding};
use crate::App;
use crate::preview::{self, PREVIEW_SIDE};
use crate::turns::reply::Reply;
use crate::turns::request::{RUN_TOOL, UsedSkill, size_text};
use crate::turns::steps::{FoundPicture, State, Step, ViewStep};

/// The tool the model looks at a picture in the sandbox with.
pub const VIEW_TOOL: &str = "view_image";

/// The largest file the model may look at, in bytes: `/work/out` holds 50 MB in all.
const MOST_BYTES: u64 = 20 << 20;

/// The longest side a picture may have to be read at all: a larger one is likely made to be
/// unreadable, and would take the server's memory.
const MOST_SIDE: u32 = 16_384;

/// What the model is told of the pictures it looked at, in the message that shows them.
const VIEWED: &str = "This message is from Nektar, not from the user: the pictures your \
                      view_image calls asked for, for you alone. The user doesn't see them here.";

/// What the model is told when it can't see pictures, and asks to.
const CANT_SEE: &str = "The chat model can't see pictures, so view_image can't show you one. \
                        Check the picture with code instead: its size, and the pixels or colors \
                        where it matters.";

/// The tool as the request describes it to the model, who may look at `most` pictures in one
/// answer (Settings): those in the `sandbox`, when the answer runs code, and those its image
/// searches found, by their ids, when it may `search` for pictures.
pub fn view_tool(most: usize, sandbox: bool, search: bool) -> Value {
    let limit = format!("At most {most} {} in one answer.", pictures(most));
    let found = "a picture an image search found (search with kind images), by its id";
    let description = if sandbox {
        let found = if search {
            format!(", or {found}")
        } else {
            String::new()
        };
        format!(
            "Look at a picture yourself: one your code wrote to /work/scratch or /work/out, or one \
             of the conversation's files in /work/in{found}. You see it in the next message, scaled \
             to at most {PREVIEW_SIDE} pixels a side; the user doesn't, and it isn't added to your \
             reply. Use it to check what your code made before you go on: a crop or a resize \
             before you hand it to a workflow, a chart before you describe it, an edit before you \
             call it done. Don't use it to show the user a picture: files written to /work/out \
             reach them anyway. PNG, JPEG and WebP; save another kind as PNG with {RUN_TOOL} \
             first. {limit}"
        )
    } else {
        format!(
            "Look at {found}, yourself: its thumbnail, in the next message. The user already sees \
             the pictures found, as a grid; this is for you to pick the right one, or say what's \
             in it. {limit}"
        )
    };
    let mut properties = serde_json::Map::new();
    if sandbox {
        properties.insert(
            "path".into(),
            json!({"type": "string", "description": "the picture's path in the sandbox, such as /work/out/crop.png or /work/in/photo.jpg"}),
        );
    }
    if search {
        properties.insert(
            "picture".into(),
            json!({"type": "string", "description": "the id an image search gave a picture, such as a1b2c3d4"}),
        );
    }
    let required: &[&str] = match (sandbox, search) {
        (true, false) => &["path"],
        (false, true) => &["picture"],
        // one or the other
        _ => &[],
    };
    json!({
        "type": "function",
        "function": {
            "name": VIEW_TOOL,
            "description": description,
            "parameters": {
                "type": "object",
                "properties": properties,
                "required": required,
            },
        },
    })
}

/// A picture the model looked at, for the message that shows it: what it is, and its data.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Viewed {
    /// its path in the sandbox, and its size as shown
    pub(super) label: String,
    /// a `data:` URL
    pub(super) url: String,
}

/// The pictures looked at in a round, as the message after its results has them.
pub(super) fn viewed_parts(viewed: &[Viewed]) -> Vec<Value> {
    let mut parts = vec![json!({"type": "text", "text": VIEWED})];
    for picture in viewed {
        parts.push(json!({"type": "text", "text": picture.label}));
        parts.push(json!({"type": "image_url", "image_url": {"url": picture.url}}));
    }
    parts
}

/// What the model is told when it calls the tool and isn't offered it, as it can't see pictures.
pub(super) fn cant_see(reply: &mut Reply, call: &Call) -> String {
    let mut step = asked(call);
    let at = reply.add_step(Step::View(&step));
    step.state = State::Err;
    step.err = Some(CANT_SEE.to_owned());
    reply.set_step(at, Step::View(&step));
    format!("Error: {CANT_SEE}")
}

/// The step of a call, as the model made it.
fn asked(call: &Call) -> ViewStep {
    let args: Value = serde_json::from_str(if call.args.is_empty() {
        "{}"
    } else {
        &call.args
    })
    .unwrap_or(Value::Null);
    let picture = args["picture"]
        .as_str()
        .map(str::trim)
        .filter(|id| !id.is_empty());
    ViewStep {
        path: args["path"].as_str().unwrap_or_default().trim().to_owned(),
        picture: picture.map(str::to_owned),
        title: None,
        state: State::Run,
        err: None,
        size: None,
        shown: None,
        hash: None,
    }
}

/// Reads the picture a call names, with a step in the reply for it: one in the sandbox, when the
/// answer runs code (`coding`), or one of the pictures image searches `found` in the chat, by
/// its id. Answers what the model is told, and the picture to show it after the round, when
/// there is one. `views` is how many it has looked at in the answer, of the `most` Settings
/// allows.
pub(super) async fn view_image(
    app: &Arc<App>,
    call: &Call,
    reply: &mut Reply,
    (coding, loaded): (Option<&mut Coding>, &[UsedSkill]),
    found: &[FoundPicture],
    (views, most): (&mut usize, usize),
) -> (String, Option<Viewed>) {
    let mut step = asked(call);
    let at = reply.add_step(Step::View(&step));
    let looked = match (&step.picture, coding) {
        (Some(id), _) => match found_picture(found, id) {
            Some(picture) => {
                step.picture = Some(picture.id.clone());
                step.title = Some(picture.title.clone());
                let name = format!("picture {} (\"{}\")", picture.id, picture.title);
                read_found(app, picture, (*views, most))
                    .await
                    .map(|read| (name, read, Some(picture.thumb.clone())))
            }
            None => Err(format!(
                "No picture an image search found in this chat has the id {id}: give one of the \
                 ids the search's results gave."
            )),
        },
        (None, Some(coding)) => find(app, reply, coding, loaded, &step.path, (*views, most))
            .await
            .map(|(path, picture)| (path, picture, None)),
        (None, None) => Err(
            "Give the id of a picture an image search found, such as picture: \"a1b2c3d4\"."
                .to_owned(),
        ),
    };
    let (answer, viewed) = match looked {
        Ok((name, picture, kept)) => {
            *views += 1;
            if step.picture.is_none() {
                step.path.clone_from(&name);
            }
            step.state = State::Ok;
            step.size = Some(picture.size);
            step.shown = (picture.shown != picture.size).then_some(picture.shown);
            let label = picture.label(&name);
            step.hash = match kept {
                Some(hash) => Some(hash),
                None => stored(app, picture.hash).await,
            };
            let answer = format!(
                "{label}, shown to you in the next message. It isn't added to your reply. {} of \
                 {most} views left in this answer.",
                most.saturating_sub(*views),
            );
            let viewed = Viewed {
                label,
                url: picture.url,
            };
            (answer, Some(viewed))
        }
        Err(why) => {
            let answer = format!("Error: {why}");
            step.state = State::Err;
            step.err = Some(why);
            (answer, None)
        }
    };
    reply.set_step(at, Step::View(&step));
    reply.save().await;
    (answer, viewed)
}

/// The picture of `found` the model names: by its id, or by more of its thumbnail's hash.
fn found_picture<'a>(found: &'a [FoundPicture], given: &str) -> Option<&'a FoundPicture> {
    let given = given.trim().to_ascii_lowercase();
    found
        .iter()
        .find(|p| p.id == given || (given.len() > p.id.len() && p.thumb.starts_with(&given)))
}

/// A found picture's thumbnail, read from the store, as the model is shown it.
async fn read_found(
    app: &Arc<App>,
    picture: &FoundPicture,
    (views, most): (usize, usize),
) -> Result<Picture, String> {
    if views >= most {
        return Err(format!(
            "At most {most} {} can be viewed in one answer: answer with what you've seen.",
            pictures(most)
        ));
    }
    let hash = picture.thumb.clone();
    let read = app.store.run(move |store| store.attachment(&hash)).await;
    let (_, bytes) = read.map_err(|_| {
        "Its thumbnail isn't kept any more: the picture was deleted, or the chat imported \
         without it."
            .to_owned()
    })?;
    tokio::task::spawn_blocking(move || Picture::of(&bytes))
        .await
        .map_err(|error| error.to_string())?
}

/// "picture" or "pictures", for `n` of them.
fn pictures(n: usize) -> &'static str {
    if n == 1 { "picture" } else { "pictures" }
}

/// The hash of a file the store keeps, for the page to show it: none for one it doesn't.
async fn stored(app: &Arc<App>, hash: String) -> Option<String> {
    let path = app.store.attachment_path(&hash)?;
    let kept = tokio::task::spawn_blocking(move || path.is_file())
        .await
        .unwrap_or(false);
    kept.then_some(hash)
}

/// The picture `given` names, read from the turn's folder: its path in full, and the picture as
/// the model is shown it. Or why it can't be.
async fn find(
    app: &Arc<App>,
    reply: &Reply,
    coding: &mut Coding,
    loaded: &[UsedSkill],
    given: &str,
    (views, most): (usize, usize),
) -> Result<(String, Picture), String> {
    if views >= most {
        return Err(format!(
            "At most {most} {} can be viewed in one answer: answer with what you've seen.",
            pictures(most)
        ));
    }
    let places = places(given)?;
    // the folder, made if no code has run yet: /work/in has the conversation's files then too
    let folder = code::folder(app, reply, coding, loaded).await?;
    let root = folder.path().to_owned();
    tokio::task::spawn_blocking(move || {
        let mut missing = None;
        for (place, relative) in places {
            match read(&root, place, &relative) {
                Err(Read::Missing) => missing = missing.or(Some((place, relative))),
                Err(Read::Unreadable(why)) => return Err(why),
                Ok(bytes) => {
                    let path = format!("{}/{}", place.sandbox(), relative.display());
                    return Ok((path, Picture::of(&bytes)?));
                }
            }
        }
        let (place, relative) = missing.expect("a path names at least one place");
        let path = format!("{}/{}", place.sandbox(), relative.display());
        Err(match place {
            Place::Out => format!(
                "There is no {path}: write it there with {RUN_TOOL} first, or check its name \
                 with a run that lists /work/out."
            ),
            Place::Scratch => format!(
                "There is no {path}: write it there with {RUN_TOOL} first, or check its name \
                 with a run that lists /work/scratch."
            ),
            Place::In => {
                format!("There is no {path}: check its name with a {RUN_TOOL} that lists /work/in.")
            }
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Where in the sandbox the view tool reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// `/work/out`, what the answer's code wrote for the user (and `/work/prev`, which runs read
    /// it as)
    Out,
    /// `/work/scratch`, the code's own working files: the turn's folder links to the
    /// conversation's
    Scratch,
    /// `/work/in`, the conversation's files
    In,
}

impl Place {
    fn sandbox(self) -> &'static str {
        match self {
            Place::Out => "/work/out",
            Place::Scratch => "/work/scratch",
            Place::In => "/work/in",
        }
    }

    /// Its folder in the turn's folder.
    fn folder(self, root: &Path) -> PathBuf {
        root.join(match self {
            Place::Out => "out",
            Place::Scratch => "scratch",
            Place::In => "in",
        })
    }
}

/// Where in the sandbox a path the model gives may be, in the order to look: each a place and the
/// path within it. A bare file name may be in any, `/work/out` first, then `/work/scratch`. A path elsewhere, or one
/// that climbs out of its place, is refused, saying what to do.
fn places(given: &str) -> Result<Vec<(Place, PathBuf)>, String> {
    let given = given.trim();
    if given.is_empty() {
        return Err("Give the picture's path, such as /work/out/crop.png.".to_owned());
    }
    let within = given
        .strip_prefix("/work/")
        .or_else(|| given.strip_prefix("work/"))
        .unwrap_or(given);
    let (first, after) = within.split_once('/').unwrap_or((within, ""));
    let named = match first {
        "out" | "prev" => Some(Place::Out),
        "scratch" => Some(Place::Scratch),
        "in" => Some(Place::In),
        _ => None,
    };
    let (places, rest): (Vec<Place>, &str) = match named.filter(|_| within.contains('/')) {
        Some(place) => (vec![place], after),
        None if !given.starts_with('/') && !within.contains('/') => {
            (vec![Place::Out, Place::Scratch, Place::In], within)
        }
        None => {
            return Err(format!(
                "{given} isn't in /work/scratch, /work/out or /work/in, where view_image reads: \
                 save the picture to /work/scratch with {RUN_TOOL} first, then view it there."
            ));
        }
    };
    let relative = Path::new(rest);
    let plain = relative
        .components()
        .all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
    if !plain || rest.is_empty() {
        return Err(format!(
            "{given} isn't a file's path in the sandbox: give one such as /work/out/crop.png."
        ));
    }
    Ok(places
        .into_iter()
        .map(|place| (place, relative.to_owned()))
        .collect())
}

/// Why a file couldn't be read.
#[derive(Debug, PartialEq)]
enum Read {
    /// there is none of that name
    Missing,
    /// there is, and it can't be shown: why, as the model is told
    Unreadable(String),
}

/// The bytes of the file at `relative` in `place` of the turn's folder at `root`: a file of its
/// own within the place, not a link out of it, and not too large.
fn read(root: &Path, place: Place, relative: &Path) -> Result<Vec<u8>, Read> {
    let folder = place.folder(root);
    let path = folder.join(relative);
    let shown = format!("{}/{}", place.sandbox(), relative.display());
    let metadata = std::fs::symlink_metadata(&path).map_err(|_| Read::Missing)?;
    if metadata.is_dir() {
        return Err(Read::Unreadable(format!(
            "{shown} is a folder: give a picture's path in it."
        )));
    }
    // a link: only to a file within the place (the repositories' files are linked, not copied)
    let real = path.canonicalize().map_err(|_| Read::Missing)?;
    let within = folder.canonicalize().is_ok_and(|f| real.starts_with(f));
    if !within || !real.is_file() {
        return Err(Read::Unreadable(format!(
            "{shown} leads outside the sandbox's files: copy the picture to /work/scratch with \
             {RUN_TOOL}, then view it there."
        )));
    }
    let size = std::fs::metadata(&real).map_err(|_| Read::Missing)?.len();
    if size > MOST_BYTES {
        return Err(Read::Unreadable(format!(
            "{shown} is {}, more than the {} a picture viewed may be: save a smaller copy to \
             /work/scratch with {RUN_TOOL}, then view that.",
            size_text(size),
            size_text(MOST_BYTES)
        )));
    }
    std::fs::read(&real).map_err(|error| Read::Unreadable(format!("{shown}: {error}")))
}

/// A picture read for the model: its size, the size it is shown at, and the data URL it is sent
/// as; and the hash of the file it came from, as the store would have it.
#[derive(Debug)]
struct Picture {
    size: [u32; 2],
    shown: [u32; 2],
    url: String,
    hash: String,
}

impl Picture {
    /// The picture in `bytes`, scaled down as an attached picture is: or why it can't be shown.
    fn of(bytes: &[u8]) -> Result<Self, String> {
        let next = format!("save it as PNG with {RUN_TOOL}, then view that");
        let format = image::guess_format(bytes).map_err(|_| {
            format!("It isn't a picture view_image can read (PNG, JPEG or WebP): {next}.")
        })?;
        if !matches!(
            format,
            ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP
        ) {
            return Err(format!(
                "It's {}, which view_image can't read (PNG, JPEG or WebP): {next}.",
                format.to_mime_type()
            ));
        }
        let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(MOST_SIDE);
        limits.max_image_height = Some(MOST_SIDE);
        reader.limits(limits);
        let picture = reader.decode().map_err(|error| match error {
            image::ImageError::Limits(_) => format!(
                "It's larger than {MOST_SIDE} pixels a side, or too large to read: save a smaller \
                 copy with {RUN_TOOL}, then view that."
            ),
            error => format!("It can't be read as {}: {error}", format.to_mime_type()),
        })?;
        let size = [picture.width(), picture.height()];
        let fits = size[0].max(size[1]) <= PREVIEW_SIDE;
        let (mime, data) = if fits && bytes.len() <= 1536 * 1024 {
            // as it is: within the side, and not large
            (format.to_mime_type(), bytes.to_vec())
        } else {
            preview::smaller(picture)?
        };
        let shown = if fits {
            size
        } else {
            let (width, height) = preview::size(Cursor::new(&data)).unwrap_or((size[0], size[1]));
            [width, height]
        };
        Ok(Picture {
            size,
            shown,
            url: format!("data:{mime};base64,{}", STANDARD.encode(&data)),
            hash: hex::encode(Sha256::digest(bytes)),
        })
    }

    /// How the model is told of it, at `path`: "/work/out/crop.png (3000×2000, shown at
    /// 1280×853)".
    fn label(&self, path: &str) -> String {
        let [width, height] = self.size;
        if self.shown == self.size {
            format!("{path} ({width}×{height})")
        } else {
            let [w, h] = self.shown;
            format!("{path} ({width}×{height}, shown at {w}×{h})")
        }
    }
}

/// What earlier answers looked at (their `view` steps, those that ended), as the call was made
/// and a note of how it went, as the conversation's later turns send them again. The pictures
/// aren't sent again.
pub fn earlier_views(steps: &[Value]) -> Vec<(Value, String)> {
    steps
        .iter()
        .filter(|s| s["kind"] == "view" && s["state"] != "run")
        .map(|s| {
            let args = match s["picture"].as_str() {
                Some(id) => json!({"picture": id}),
                None => json!({"path": s["path"]}),
            };
            let note = match (s["state"].as_str(), s["err"].as_str()) {
                (_, Some(err)) => format!("Error: {err}"),
                (Some("stopped"), _) => "The user stopped it.".to_owned(),
                _ => {
                    let size = match s["size"].as_array().map(Vec::as_slice) {
                        Some([width, height]) => format!(" ({width}×{height})"),
                        _ => String::new(),
                    };
                    format!(
                        "You looked at it in that answer{size}. Pictures viewed aren't kept in \
                         the conversation: view it again to see it."
                    )
                }
            };
            (args, note)
        })
        .collect()
}

/// What an earlier answer looked at, each view a call and its result; `key` names the calls.
pub fn view_exchange(steps: &[Value], key: &str) -> Vec<Value> {
    earlier_views(steps)
        .into_iter()
        .enumerate()
        .flat_map(|(i, (args, note))| {
            let id = format!("call_view_{key}_{i}");
            let call = json!({
                "id": id, "type": "function",
                "function": {"name": VIEW_TOOL, "arguments": args.to_string()},
            });
            [
                json!({"role": "assistant", "content": "", "tool_calls": [call]}),
                json!({"role": "tool", "tool_call_id": id, "name": VIEW_TOOL, "content": note}),
            ]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::path::PathBuf;

    use image::{ImageFormat, RgbImage, RgbaImage};
    use serde_json::json;

    use super::{
        CANT_SEE, FoundPicture, MOST_BYTES, Picture, Place, Read, VIEWED, Viewed, earlier_views,
        found_picture, read, view_exchange, view_tool, viewed_parts,
    };

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        RgbImage::from_pixel(width, height, image::Rgb([200, 40, 40]))
            .write_to(&mut out, ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn a_path_names_out_scratch_or_in_and_a_bare_name_any() {
        let places = |given: &str| super::places(given);
        let one = |place, path: &str| vec![(place, PathBuf::from(path))];
        assert_eq!(
            places("/work/out/crop.png").unwrap(),
            one(Place::Out, "crop.png")
        );
        assert_eq!(
            places("/work/prev/a/b.png").unwrap(),
            one(Place::Out, "a/b.png")
        );
        assert_eq!(places("out/crop.png").unwrap(), one(Place::Out, "crop.png"));
        assert_eq!(
            places("/work/in/skills/Charts/logo.webp").unwrap(),
            one(Place::In, "skills/Charts/logo.webp")
        );
        assert_eq!(
            places("/work/scratch/steps/1.png").unwrap(),
            one(Place::Scratch, "steps/1.png")
        );
        assert_eq!(
            places("crop.png").unwrap(),
            vec![
                (Place::Out, PathBuf::from("crop.png")),
                (Place::Scratch, PathBuf::from("crop.png")),
                (Place::In, PathBuf::from("crop.png"))
            ]
        );
        // elsewhere, or climbing out: refused, saying what to do
        let why = places("/tmp/crop.png").unwrap_err();
        assert!(
            why.contains("save the picture to /work/scratch with run"),
            "{why}"
        );
        assert!(places("/work/out/../in/x.png").is_err());
        assert!(places("/work/out/").is_err());
        assert!(
            places("  ")
                .unwrap_err()
                .starts_with("Give the picture's path")
        );
    }

    #[test]
    fn a_file_is_read_only_within_its_place_and_not_too_large() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("out/charts")).unwrap();
        std::fs::create_dir_all(root.join("in")).unwrap();
        std::fs::write(root.join("out/charts/a.png"), png(4, 4)).unwrap();
        std::fs::write(root.join("secret.txt"), "no").unwrap();
        std::os::unix::fs::symlink(root.join("secret.txt"), root.join("out/link.png")).unwrap();
        std::os::unix::fs::symlink(root.join("out/charts/a.png"), root.join("out/same.png"))
            .unwrap();

        let relative = |path: &str| PathBuf::from(path);
        assert_eq!(
            read(root, Place::Out, &relative("charts/a.png")).unwrap(),
            png(4, 4)
        );
        assert_eq!(
            read(root, Place::Out, &relative("same.png")).unwrap(),
            png(4, 4),
            "a link within the place is followed"
        );
        assert_eq!(
            read(root, Place::In, &relative("charts/a.png")),
            Err(Read::Missing)
        );
        let Err(Read::Unreadable(why)) = read(root, Place::Out, &relative("link.png")) else {
            panic!("a link out of the place is read");
        };
        assert!(why.contains("leads outside"), "{why}");
        let Err(Read::Unreadable(why)) = read(root, Place::Out, &relative("charts")) else {
            panic!("a folder is read");
        };
        assert!(why.contains("is a folder"), "{why}");

        let large = std::fs::File::create(root.join("out/large.png")).unwrap();
        large.set_len(MOST_BYTES + 1).unwrap();
        let Err(Read::Unreadable(why)) = read(root, Place::Out, &relative("large.png")) else {
            panic!("a file too large is read");
        };
        assert!(why.contains("save a smaller copy"), "{why}");
    }

    #[test]
    fn a_large_picture_is_shown_scaled_and_a_small_one_as_it_is() {
        let small = png(300, 200);
        let picture = Picture::of(&small).unwrap();
        assert_eq!((picture.size, picture.shown), ([300, 200], [300, 200]));
        assert!(picture.url.starts_with("data:image/png;base64,"));
        assert_eq!(
            picture.label("/work/out/a.png"),
            "/work/out/a.png (300×200)"
        );

        let large = png(3000, 2000);
        let picture = Picture::of(&large).unwrap();
        assert_eq!((picture.size, picture.shown), ([3000, 2000], [1280, 853]));
        // no transparency: as JPEG, as an attached picture's preview is
        assert!(picture.url.starts_with("data:image/jpeg;base64,"));
        assert_eq!(
            picture.label("/work/out/b.png"),
            "/work/out/b.png (3000×2000, shown at 1280×853)"
        );
        // the hash is the file's, as the store has it
        assert_eq!(picture.hash.len(), 64);

        let mut out = Cursor::new(Vec::new());
        RgbaImage::new(2000, 100)
            .write_to(&mut out, ImageFormat::Png)
            .unwrap();
        let clear = Picture::of(&out.into_inner()).unwrap();
        assert!(
            clear.url.starts_with("data:image/png;base64,"),
            "transparency stays"
        );
    }

    #[test]
    fn what_isn_t_a_picture_it_reads_is_refused_saying_what_to_do() {
        let why = Picture::of(b"<svg xmlns='http://www.w3.org/2000/svg'/>").unwrap_err();
        assert_eq!(
            why,
            "It isn't a picture view_image can read (PNG, JPEG or WebP): save it as PNG with run, \
             then view that."
        );
        let gif = b"GIF89a\x01\x00\x01\x00\x00\x00\x00;";
        let why = Picture::of(gif).unwrap_err();
        assert!(
            why.starts_with("It's image/gif, which view_image can't read"),
            "{why}"
        );
        let mut broken = png(10, 10);
        broken.truncate(40);
        assert!(
            Picture::of(&broken)
                .unwrap_err()
                .starts_with("It can't be read as image/png")
        );
    }

    #[test]
    fn the_pictures_go_in_one_message_each_named() {
        let parts = viewed_parts(&[Viewed {
            label: "/work/out/a.png (4×4)".into(),
            url: "data:image/png;base64,AAAA".into(),
        }]);
        assert_eq!(
            parts,
            vec![
                json!({"type": "text", "text": VIEWED}),
                json!({"type": "text", "text": "/work/out/a.png (4×4)"}),
                json!({"type": "image_url", "image_url": {"url": "data:image/png;base64,AAAA"}}),
            ]
        );
    }

    #[test]
    fn later_answers_are_told_what_was_viewed_and_not_shown_it_again() {
        let steps = [
            json!({"kind": "view", "path": "/work/out/crop.png", "state": "ok", "size": [640, 480],
                   "hash": "abc"}),
            json!({"kind": "view", "path": "/tmp/x.png", "state": "err", "err": "Not there."}),
            json!({"kind": "view", "path": "/work/out/late.png", "state": "run"}),
            json!({"kind": "run", "code": "1", "state": "ok"}),
        ];
        let exchange = view_exchange(&steps, "3");
        assert_eq!(
            exchange.len(),
            4,
            "a call and its result for each that ended"
        );
        assert_eq!(
            exchange[0]["tool_calls"][0]["function"]["arguments"],
            r#"{"path":"/work/out/crop.png"}"#
        );
        assert_eq!(exchange[1]["tool_call_id"], "call_view_3_0");
        assert_eq!(
            exchange[1]["content"],
            "You looked at it in that answer (640×480). Pictures viewed aren't kept in the \
             conversation: view it again to see it."
        );
        assert_eq!(exchange[3]["content"], "Error: Not there.");
        // no picture goes with them
        assert!(
            !serde_json::to_string(&exchange)
                .unwrap()
                .contains("image_url")
        );
    }

    #[test]
    fn the_tool_says_when_to_use_it() {
        let tool = view_tool(30, true, false);
        let description = tool["function"]["description"].as_str().unwrap();
        assert!(description.contains("At most 30 pictures in one answer."));
        let one = view_tool(1, true, false);
        assert!(
            one["function"]["description"]
                .as_str()
                .unwrap()
                .contains("At most 1 picture in one answer.")
        );
        assert!(description.contains("a crop or a resize before you hand it to a workflow"));
        assert!(description.contains("the user doesn't"));
        assert_eq!(tool["function"]["parameters"]["required"], json!(["path"]));
        // a model that can't see, and calls it all the same, is told what to do instead
        assert!(CANT_SEE.contains("Check the picture with code instead"));
    }

    #[test]
    fn the_tool_takes_a_found_picture_s_id_when_the_answer_may_search_for_pictures() {
        let both = view_tool(30, true, true);
        let description = both["function"]["description"].as_str().unwrap();
        assert!(description.contains("or a picture an image search found"));
        let properties = &both["function"]["parameters"]["properties"];
        assert!(properties["path"].is_object() && properties["picture"].is_object());
        assert_eq!(both["function"]["parameters"]["required"], json!([]));

        let found = view_tool(5, false, true);
        let description = found["function"]["description"].as_str().unwrap();
        assert!(description.starts_with("Look at a picture an image search found"));
        assert!(description.contains("At most 5 pictures in one answer."));
        assert!(!description.contains("/work/"));
        let properties = &found["function"]["parameters"]["properties"];
        assert!(properties["path"].is_null());
        assert_eq!(
            found["function"]["parameters"]["required"],
            json!(["picture"])
        );
    }

    #[test]
    fn a_found_picture_is_named_by_its_id_or_more_of_its_hash() {
        let picture = |id: &str, thumb: &str| FoundPicture {
            id: id.into(),
            title: String::new(),
            page: String::new(),
            image: String::new(),
            size: None,
            engine: None,
            thumb: thumb.into(),
        };
        let found = [
            picture("a1b2c3d4", &format!("a1b2c3d4{}", "e".repeat(56))),
            picture("ffff0000", &format!("ffff0000{}", "1".repeat(56))),
        ];
        assert_eq!(found_picture(&found, " FFFF0000 ").unwrap().id, "ffff0000");
        assert_eq!(
            found_picture(&found, "a1b2c3d4eeee").unwrap().id,
            "a1b2c3d4"
        );
        assert!(found_picture(&found, "a1b2").is_none());
        assert!(found_picture(&found, "a1b2c3d4ffff").is_none());
        assert!(found_picture(&found, "").is_none());
    }

    #[test]
    fn a_later_answer_is_told_of_a_found_picture_it_looked_at_by_its_id() {
        let steps = [
            json!({"kind": "view", "path": "", "picture": "a1b2c3d4", "title": "Kalmar",
                   "state": "ok", "size": [300, 200]}),
            json!({"kind": "view", "path": "/work/out/crop.png", "state": "ok"}),
        ];
        let earlier = earlier_views(&steps);
        assert_eq!(earlier[0].0, json!({"picture": "a1b2c3d4"}));
        assert!(earlier[0].1.contains("(300×200)"));
        assert_eq!(earlier[1].0, json!({"path": "/work/out/crop.png"}));
    }
}
