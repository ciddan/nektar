//! Image search: `search` with `kind: "images"`, offered when SearXNG answers. The server keeps
//! each picture's thumbnail in the store, named by the reply's step, so the page shows them as a
//! grid without asking other sites, and they go with the chat. The model is told what was found
//! as text; it may look at the thumbnails it chooses with `view_image`, by their ids.

use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use serde_json::{Map, Value};
use tokio::time::{Instant, timeout_at};

use super::code::CodeLimits;
use super::pictures::keep_picture;
use super::view::VIEW_TOOL;
use super::web::Asked;
use crate::App;
use crate::turns::request::DOWNLOAD_TOOL;
use crate::turns::steps::{FoundPicture, ImageSearchStep};
use crate::web::{MOST_IMAGE_RESULTS, PictureSearch, SafeSearch, WebError};

/// The most pictures an image search returns when Settings doesn't say: "Image results".
const IMAGE_RESULTS: usize = 12;

/// How many characters of a thumbnail's hash name its picture to the model.
pub const ID_LENGTH: usize = 8;

/// The largest thumbnail kept, in bytes: a safety bound, not a setting. Search engines'
/// thumbnails are tens of kilobytes; one larger isn't a thumbnail.
const THUMB_BYTES: u64 = 1 << 20;

/// How long fetching a search's thumbnails may take, all of them: a safety bound, not a setting.
/// One not fetched by then is left out of the grid.
const THUMBS_TIME: Duration = Duration::from_secs(15);

/// How many times a search for a number of pictures is filled up, when thumbnails couldn't be
/// kept: a safety bound, not a setting.
const FILLS: usize = 3;

/// How many thumbnails are fetched at once.
const THUMB_FETCHES: usize = 4;

/// The thumbnails kept: those the model can be shown, as well as the page.
const THUMB_TYPES: [&str; 3] = ["image/jpeg", "image/png", "image/webp"];

/// The longest address the model is given, in bytes: a signed address may run to kilobytes,
/// and later answers are given them all again.
const ADDRESS_MOST: usize = 300;

/// Settings' image search: the most pictures one may return, what safe search lets through, and
/// how many pictures the model may look at in one answer (Settings' "Pictures the model may
/// look at", which `view_image` shares with the sandbox's pictures).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageSearching {
    pub most: usize,
    pub safe: SafeSearch,
    pub views: usize,
}

impl Default for ImageSearching {
    fn default() -> Self {
        ImageSearching {
            most: IMAGE_RESULTS,
            safe: SafeSearch::Moderate,
            views: CodeLimits::VIEWS,
        }
    }
}

impl ImageSearching {
    /// How many pictures a search returns that asks for `count`: the most, when it doesn't say.
    pub fn count(self, count: Option<usize>) -> usize {
        count.map_or(self.most, |n| n.clamp(1, self.most))
    }

    /// What Settings has, each kept within its bounds; the defaults where it has none.
    pub fn from_settings(settings: &Map<String, Value>) -> Self {
        let number = |key: &str| {
            settings
                .get(key)
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok())
        };
        ImageSearching {
            most: number("imageResults").map_or(IMAGE_RESULTS, |n| n.clamp(1, MOST_IMAGE_RESULTS)),
            safe: SafeSearch::from_setting(settings.get("imageSafeSearch").and_then(Value::as_str)),
            views: number("codeViews")
                .map_or(CodeLimits::VIEWS, |n| n.clamp(1, CodeLimits::MOST_VIEWS)),
        }
    }
}

/// What the model is told it can do with the pictures found: look at them (it sees pictures),
/// and fetch one for its code (`download_file` is offered).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Next {
    pub(super) look: bool,
    pub(super) download: bool,
}

/// Searches for pictures, keeps their thumbnails, and fills in the step: answers what the model
/// is told, or why there's nothing.
pub(super) async fn search_images(
    app: &Arc<App>,
    Asked {
        q,
        engine,
        page,
        count,
    }: Asked<'_>,
    step: &mut ImageSearchStep,
    searching: ImageSearching,
    next: Next,
) -> Result<String, String> {
    if q.trim().is_empty() {
        return Err("empty search".into());
    }
    let search = PictureSearch {
        query: q,
        n: searching.count(count),
        safe: searching.safe,
        engine,
        page,
    };
    step.count = count.map(|_| search.n);
    let rows = |found: &Value| found["results"].as_array().cloned().unwrap_or_default();
    let found = app
        .web
        .search_images(&search)
        .await
        .map_err(|error| match error {
            WebError::BadRequest(why) | WebError::Missing(why) | WebError::Failed(why) => why,
        })?;
    let until = Instant::now() + THUMBS_TIME;
    let found = rows(&found);
    let mut asked = found.len();
    let mut lost = keep_thumbnails(app, found, until, &mut step.pictures).await;
    // a number asked for is met with the next ones found, when there are more
    for _ in 0..FILLS {
        if count.is_none() || lost.is_empty() || Instant::now() >= until {
            break;
        }
        let Ok(found) = app.web.replace_pictures(&search, &lost).await else {
            break;
        };
        let mut next = rows(&found);
        next.retain(|row| {
            !step
                .pictures
                .iter()
                .any(|p| row["image"] == p.image.as_str())
        });
        asked += next.len();
        lost = keep_thumbnails(app, next, until, &mut step.pictures).await;
    }
    if asked > 0 && step.pictures.is_empty() {
        return Err(format!(
            "{asked} {} found, and none of their thumbnails could be fetched",
            pictures(asked)
        ));
    }
    Ok(found_text(q, page, &step.pictures, next))
}

/// Fetches and keeps the thumbnails of SearXNG's `rows`, a few at a time, `until` then: adds the
/// pictures whose thumbnail was kept to `pictures`, in order, each once, and answers the
/// addresses of the others.
async fn keep_thumbnails(
    app: &Arc<App>,
    rows: Vec<Value>,
    until: Instant,
    pictures: &mut Vec<FoundPicture>,
) -> Vec<String> {
    let kept: Vec<(Value, Option<String>)> = futures_util::stream::iter(rows)
        .map(|row| async move {
            let thumb = row["thumb"].as_str().unwrap_or_default().to_owned();
            let limits = (THUMB_BYTES, THUMBS_TIME);
            let keep = keep_picture(
                app,
                &thumb,
                limits,
                &THUMB_TYPES,
                "an image search's thumbnail",
            );
            let hash = timeout_at(until, keep).await.ok().flatten();
            (row, hash)
        })
        .buffered(THUMB_FETCHES)
        .collect()
        .await;
    let mut lost = Vec::new();
    for (row, hash) in kept {
        let text = |key: &str| row[key].as_str().unwrap_or_default().to_owned();
        let Some(hash) = hash.filter(|hash| pictures.iter().all(|p| p.thumb != *hash)) else {
            lost.push(text("image"));
            continue;
        };
        let number = |key: &str| row[key].as_u64().and_then(|n| u32::try_from(n).ok());
        pictures.push(FoundPicture {
            id: hash[..ID_LENGTH].to_owned(),
            title: text("title"),
            page: text("page"),
            image: text("image"),
            size: number("width").zip(number("height")).map(|(w, h)| [w, h]),
            engine: row["engine"].as_str().map(str::to_owned),
            thumb: hash,
        });
    }
    lost
}

/// "picture" or "pictures", for `n` of them.
fn pictures(n: usize) -> &'static str {
    if n == 1 { "picture" } else { "pictures" }
}

/// What the model is told of a page of an image search: a line for each picture, by its id, and what it
/// may do next.
fn found_text(q: &str, page: usize, found: &[FoundPicture], next: Next) -> String {
    let search = if page > 1 {
        format!("Image search \"{q}\", page {page}")
    } else {
        format!("Image search \"{q}\"")
    };
    if found.is_empty() {
        let none = if page > 1 {
            "no more pictures: it is past the last"
        } else {
            "no pictures found"
        };
        return format!("{search}: {none}.");
    }
    let mut lines = vec![format!(
        "{search}: {} {}, shown to the user as a grid in your reply. You have their \
         titles, not the pictures.",
        found.len(),
        pictures(found.len())
    )];
    lines.extend(found.iter().map(picture_line));
    if next.look {
        lines.push(format!(
            "To look at some of them yourself, call {VIEW_TOOL} with an id, one picture each call."
        ));
    }
    if next.download {
        lines.push(format!(
            "To use one in code, fetch its picture's address with {DOWNLOAD_TOOL}."
        ));
    }
    lines.join("\n")
}

/// What a later answer is told of an earlier image search: the same lines, as of then.
pub(crate) fn found_then(q: &str, page: usize, found: &[FoundPicture]) -> String {
    found_text(q, page, found, Next::default()).replacen(
        "shown to the user as a grid in your reply",
        "shown to the user as a grid then",
        1,
    )
}

/// A picture as the model is told of it: "a1b2c3d4: Kalmar slott (1600×1067), on
/// https://…; picture https://…".
fn picture_line(picture: &FoundPicture) -> String {
    let title = if picture.title.is_empty() {
        "untitled".to_owned()
    } else {
        picture.title.clone()
    };
    let size = picture
        .size
        .map(|[w, h]| format!(" ({w}×{h})"))
        .unwrap_or_default();
    let address = |url: &str, what: &str| {
        if url.len() <= ADDRESS_MOST {
            url.to_owned()
        } else {
            format!("({what} address too long to give)")
        }
    };
    format!(
        "{}: {title}{size}, on {}; picture {}",
        picture.id,
        address(&picture.page, "page"),
        address(&picture.image, "picture"),
    )
}

/// The pictures of a saved `imagesearch` step, as the store keeps it.
pub(crate) fn step_pictures(step: &Value) -> Vec<FoundPicture> {
    step["pictures"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| serde_json::from_value(p.clone()).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn picture(id: &str, image: &str) -> FoundPicture {
        FoundPicture {
            id: id.into(),
            title: "Kalmar slott".into(),
            page: "https://example.com/kalmar".into(),
            image: image.into(),
            size: Some([1600, 1067]),
            engine: Some("bing images".into()),
            thumb: format!("{id}{}", "0".repeat(56)),
        }
    }

    #[test]
    fn settings_are_kept_within_their_bounds() {
        let read = |settings: Value| ImageSearching::from_settings(settings.as_object().unwrap());
        assert_eq!(read(json!({})), ImageSearching::default());
        let set = read(json!({"imageResults": 20, "imageSafeSearch": "off", "codeViews": 7}));
        assert_eq!((set.most, set.safe, set.views), (20, SafeSearch::Off, 7));
        let wild = read(json!({"imageResults": 1000, "imageSafeSearch": "none", "codeViews": 0}));
        assert_eq!(
            (wild.most, wild.safe, wild.views),
            (MOST_IMAGE_RESULTS, SafeSearch::Moderate, 1)
        );
        assert_eq!(read(json!({"imageResults": 0})).most, 1);
        assert_eq!(
            read(json!({"imageSafeSearch": "strict"})).safe,
            SafeSearch::Strict
        );
    }

    #[test]
    fn a_search_finds_as_many_as_it_asks_for_up_to_the_setting() {
        let count = |most, count| {
            let searching = ImageSearching {
                most,
                ..ImageSearching::default()
            };
            searching.count(count)
        };
        assert_eq!(count(50, None), 50);
        assert_eq!(count(50, Some(2)), 2);
        assert_eq!(count(50, Some(40)), 40);
        assert_eq!(count(50, Some(80)), 50);
        assert_eq!(count(50, Some(0)), 1);
    }

    #[test]
    fn the_model_is_told_each_picture_by_its_id_and_what_it_may_do() {
        let long = format!("https://example.com/{}", "a".repeat(400));
        let found = [
            picture("a1b2c3d4", "https://example.com/k.jpg"),
            picture("e5f6a7b8", &long),
        ];
        let text = found_text(
            "Kalmar slott",
            1,
            &found,
            Next {
                look: true,
                download: true,
            },
        );
        assert!(text.starts_with("Image search \"Kalmar slott\": 2 pictures, shown to the user"));
        assert!(text.contains(
            "a1b2c3d4: Kalmar slott (1600×1067), on https://example.com/kalmar; picture \
             https://example.com/k.jpg"
        ));
        assert!(text.contains("e5f6a7b8: Kalmar slott (1600×1067), on https://example.com/kalmar; picture (picture address too long to give)"));
        assert!(text.contains("call view_image with an id"));
        assert!(text.contains("download_file"));

        let plain = found_text("Kalmar slott", 1, &found[..1], Next::default());
        assert!(plain.contains("1 picture, shown"));
        assert!(!plain.contains("view_image") && !plain.contains("download_file"));
        assert_eq!(
            found_text("nothing", 1, &[], Next::default()),
            "Image search \"nothing\": no pictures found."
        );
        let second = found_text("Kalmar slott", 2, &found, Next::default());
        assert!(second.starts_with("Image search \"Kalmar slott\", page 2: 2 pictures, shown"));
        assert_eq!(
            found_text("Kalmar slott", 3, &[], Next::default()),
            "Image search \"Kalmar slott\", page 3: no more pictures: it is past the last."
        );
    }

    #[test]
    fn a_saved_step_gives_its_pictures_back() {
        let kept = picture("a1b2c3d4", "https://example.com/k.jpg");
        let step = json!({"kind": "imagesearch", "q": "x", "state": "ok",
                          "pictures": [kept, {"id": "broken"}]});
        assert_eq!(step_pictures(&step), vec![kept]);
    }
}
