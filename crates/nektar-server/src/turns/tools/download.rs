//! The download tool: a file from a public URL that the server fetches for the model's code.
//! It's kept as a file of the reply, so the code finds it read-only in `/work/in`, in this
//! answer and later ones, and the user can save it. The sandbox itself stays offline: the server
//! fetches, and the code only reads (see web/mod.rs, `WebSearch::download`).

use std::sync::Arc;
use std::time::Duration;

use percent_encoding::percent_decode_str;
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use super::Offered;
use super::args::{text, text_if_any};
use super::code::{Coding, Written, slot_pictures};
use super::family::no_tool;
use super::outcome::{Outcome, failed};
use super::shared::Calling;
use crate::App;
use crate::fs_util::{mime_for, safe_name, unique_name};
use crate::num::counted;
use crate::num::spoken;
use crate::page_limits::DownloadLimits;
use crate::repos;
use crate::store::plain_mime;
use crate::turns::reply::Reply;
use crate::turns::request::size_text;
use crate::turns::steps::{DownloadStep, State, Step};
use crate::web::{Downloaded, WebError};

impl DownloadLimits {
    pub fn bytes(self) -> u64 {
        self.mb << 20
    }

    pub fn duration(self) -> Duration {
        Duration::from_secs(self.time)
    }
}

pub const DOWNLOAD_TOOL: &str = "download_file";

/// The tool that downloads a file for the code, within `limits`. It says where addresses come
/// from, naming search and open when they're `offered`.
pub fn download_tool(limits: DownloadLimits, offered: Offered) -> Value {
    let (pages, found) = if offered.web {
        (
            "not web pages to read: use open for those",
            "a search's results, the links open gives from a page, the user, or an address you are \
             sure of",
        )
    } else {
        (
            "not web pages to read",
            "the user, or an address you are sure of",
        )
    };
    let description = format!(
        "Download a file from a public http or https URL for the code you run: the server \
         fetches it, and your runs in this conversation, now and in later answers, find it \
         read-only in /work/in. The user can download it too. It's for data your code reads (a \
         CSV or GeoJSON file, a picture, a PDF, an archive), {pages}. Take the address from \
         {found}: don't guess a file's path on a site. At most {} a file and {} a download, {} \
         in one answer. Fetch what you need in one file, rather than many tiles or pages from \
         one site: many sites, such as OpenStreetMap's tile servers, don't allow that.",
        crate::fetch::limit_text(limits.bytes()),
        spoken(limits.duration()),
        counted(limits.count, "download"),
    );
    json!({
        "type": "function",
        "function": {
            "name": DOWNLOAD_TOOL,
            "description": description,
            "parameters": {
                "type": "object",
                "properties": {
                    "url": {"type": "string", "description": "the file's http or https URL"},
                    "name": {"type": "string", "description": "the file's name in /work/in, with its extension; by default the one the server gives, else the URL's"},
                },
                "required": ["url"],
            },
        },
    })
}

/// What a call of the download tool gives.
#[derive(Default, Deserialize)]
#[serde(default)]
struct DownloadArgs {
    #[serde(deserialize_with = "text")]
    url: String,
    #[serde(deserialize_with = "text_if_any")]
    name: Option<String>,
}

/// Downloads the file a call names, with a step in the reply for it, and gives it to the code
/// that runs after it. Answers what the model is given: where the code finds it, its type and
/// size, and what's left of the answer's downloads. A file's page on GitHub or GitLab is
/// fetched from the file's own address. A refusal names what can do instead, among the tools
/// `offered`.
pub(super) async fn download_file(at: Calling<'_>) -> Outcome {
    let (app, call, reply, offered, shared) = (at.app, at.call, at.reply, at.offered, at.shared);
    let Some(coding) = &mut shared.coding else {
        return no_tool(&call.name);
    };
    // the pictures a workflow may be handed, where the conversation runs workflows: a picture
    // downloaded joins them
    let pictures = shared.comfy.as_ref().map(|_| &mut shared.in_chat);
    let limits = coding.limits.downloads;
    let asked: DownloadArgs = at.args.read();
    let (url, given) = (asked.url.as_str(), asked.name.as_deref());
    // a file's page in a repository: the file itself is at another address
    let raw = repos::repo_page(url, &[]).and_then(|page| page.raw());
    let fetched_from = raw.as_deref().unwrap_or(url);
    // a link that can't be fetched is refused before anything is asked of the network, and
    // doesn't count
    let fetchable = Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "http" | "https"));
    if fetchable && let Some(refused) = used_up(coding, limits.count) {
        return Outcome::past_limit(refused);
    }
    let mut step = DownloadStep {
        url: url.to_owned(),
        final_url: None,
        name: given.map(str::to_owned),
        mime: None,
        size: None,
        hash: None,
        path: None,
        state: State::Run,
        err: None,
    };
    let at = reply.add_step(Step::Download(step.clone()));

    // a link refused before any request (not public, a password in it) counts as neither
    let mut asked = fetchable;
    // the next step after a refusal, for this answer alone: the step keeps the reason
    let mut next = String::new();
    let fetched = if fetchable {
        let folder = app.store.incoming().to_owned();
        app.web
            .download(fetched_from, &folder, limits.bytes(), limits.duration())
            .await
            .map_err(|error| match error {
                WebError::Missing(why) => {
                    next = no_file_there(offered);
                    format!("{why}: there is no file at that address.")
                }
                WebError::BadRequest(why) => {
                    asked = false;
                    why
                }
                WebError::Failed(why) => why,
            })
    } else {
        Err("http and https links only".to_owned())
    };
    let kept = match fetched {
        Ok(downloaded) => keep(app, reply, given, downloaded).await,
        Err(why) => Err(why),
    };
    if asked {
        match kept {
            Ok(_) => coding.downloads += 1,
            Err(_) => coding.failed_downloads += 1,
        }
    }
    let left = downloads_left(coding, limits.count);
    let answer = match kept {
        Ok(file) => {
            let name = coding.add_original(&file.name, &file.hash, file.path.clone());
            let slotted = pictures.is_some_and(|pictures| {
                let written = Written {
                    name: file.name.clone(),
                    hash: file.hash.clone(),
                    mime: file.mime,
                };
                !slot_pictures(pictures, &[written]).is_empty()
            });
            let path = format!("/work/in/{name}");
            let mut answer = download_answer(&file, &path, slotted);
            if raw.is_some() {
                answer.push_str(&format!(
                    "\n\n{url} is the file's page: the file was fetched from its own address, \
                     {fetched_from}."
                ));
            }
            if file.mime == "text/html" && offered.web {
                answer.push_str("\n\nIt's a web page: open reads a page's text and links.");
            }
            step.state = State::Ok;
            step.final_url = Some(file.url);
            step.name = Some(file.name);
            step.mime = Some(file.mime.to_owned());
            step.size = Some(file.size);
            step.hash = Some(file.hash);
            step.path = Some(path);
            format!("{answer}\n\n{left}").into()
        }
        Err(why) => failed(&mut step, why).and(&format!("{next}\n\n{left}")),
    };
    reply.set_step(at, Step::Download(step.clone()));
    reply.save().await;
    answer
}

/// Why the answer may download no more, when it may not: its downloads, or its failures, are
/// used up.
fn used_up(coding: &Coding, count: usize) -> Option<String> {
    if coding.downloads >= count {
        Some("Download limit reached for this answer: go on with the files you have.".to_owned())
    } else if coding.failed_downloads >= count {
        Some(
            "Download limit reached for this answer, as many downloads as may fail have failed: \
             go on with the files you have."
                .to_owned(),
        )
    } else {
        None
    }
}

/// What's left of the answer's downloads: those that may be fetched, and those that may fail;
/// none, once either is used up.
fn downloads_left(coding: &Coding, count: usize) -> String {
    if used_up(coding, count).is_some() {
        return "No downloads left in this answer.".to_owned();
    }
    format!(
        "{} of {count} downloads left in this answer; {} more may fail.",
        count - coding.downloads,
        count - coding.failed_downloads,
    )
}

/// What to do when there's no file at an address: not guess another, but find the address
/// where it's given, with the tools `offered` (web: a round of searches and pages left).
fn no_file_there(offered: Offered) -> String {
    if offered.web {
        " Don't guess another path: find the file's address with search, or open the page that \
         links to it and take the address from its links."
            .to_owned()
    } else {
        " Don't guess another path: ask the user for the file's address.".to_owned()
    }
}

/// A file downloaded and kept.
struct Kept {
    name: String,
    hash: String,
    mime: &'static str,
    size: u64,
    /// where it came from, after redirects
    url: String,
    /// where the store keeps it
    path: std::path::PathBuf,
}

/// Keeps a file downloaded in the store, and names it on the reply with the URL it came from,
/// under a name no other file of the reply has.
async fn keep(
    app: &Arc<App>,
    reply: &mut Reply,
    given: Option<&str>,
    downloaded: Downloaded,
) -> Result<Kept, String> {
    let Downloaded {
        url,
        content_type,
        disposition,
        size,
        hash,
        head,
        file,
    } = downloaded;
    let named = name_from(given, &disposition, &url);
    let mime = file_type(&content_type, &named, &head);
    let name = safe_name(&with_extension(&named, mime));
    let stored = {
        let hash = hash.clone();
        app.store
            .run(move |store| store.keep_file(mime, file, &hash, size))
            .await
    };
    if let Err(error) = stored {
        tracing::warn!(target: crate::telemetry::LOCAL, "keeping {name}, downloaded from {url}: {error}");
        return Err("the file couldn't be kept".to_owned());
    }
    let path = app
        .store
        .attachment_path(&hash)
        .ok_or("the file couldn't be kept")?;
    let mut files = reply.field("files");
    // the same file downloaded again under its name is there already; any other file of the
    // reply keeps its name, and this one takes one of its own
    let again = files
        .iter()
        .any(|f| f["name"] == name.as_str() && f["hash"] == hash.as_str() && f["url"].is_string());
    let name = if again {
        name
    } else {
        let taken: Vec<String> = files
            .iter()
            .filter_map(|f| f["name"].as_str().map(str::to_owned))
            .collect();
        let name = unique_name(&name, &taken);
        files.push(json!({"name": name, "hash": hash, "mime": mime, "size": size, "url": url}));
        reply.set("files", json!(files));
        name
    };
    Ok(Kept {
        name,
        hash,
        mime,
        size,
        url,
        path,
    })
}

/// What the model is told of a file downloaded: where the code finds it, its type and size, and
/// when it's a picture a workflow can take (`slotted`), the name it takes it by: its name among
/// the reply's files, which may not be its name in `/work/in`.
fn download_answer(file: &Kept, path: &str, slotted: bool) -> String {
    let mut answer = format!(
        "Downloaded {} ({}, {}) from {}. Code finds it read-only in {path}, in this answer and \
         later ones. The user can download it too.",
        file.name,
        file.mime,
        size_text(file.size),
        file.url,
    );
    if slotted {
        answer.push_str(&format!(
            "\n\ngenerate_image takes {} by file name, in a slot that takes a picture.",
            file.name
        ));
    }
    answer
}

/// A file's name: the one the model `given`, else the one the server's Content-Disposition
/// gives, else the last part of the URL's path; each made safe for `/work/in`, and cut, in
/// bytes, before its extension ([`safe_name`]).
pub(super) fn name_from(given: Option<&str>, disposition: &str, url: &str) -> String {
    let from_path = || {
        let url = Url::parse(url).ok()?;
        let last = url.path_segments()?.rfind(|part| !part.is_empty())?;
        Some(percent_decode_str(last).decode_utf8_lossy().into_owned())
    };
    let name = given
        .map(str::to_owned)
        .or_else(|| disposition_name(disposition))
        .or_else(from_path)
        .unwrap_or_default();
    safe_name(&name)
}

/// The file name a Content-Disposition gives: its `filename*` (RFC 8187), else its
/// `filename`.
fn disposition_name(disposition: &str) -> Option<String> {
    let mut plain = None;
    for part in disposition.split(';').map(str::trim) {
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        if key == "filename*" {
            // charset'language'percent-encoded
            let encoded = value.splitn(3, '\'').nth(2)?;
            let name = percent_decode_str(encoded).decode_utf8_lossy().into_owned();
            if !name.trim().is_empty() {
                return Some(name);
            }
        } else if key == "filename" {
            let name = value.trim_matches('"').to_owned();
            if !name.trim().is_empty() {
                plain = Some(name);
            }
        }
    }
    plain
}

const OCTET_STREAM: &str = "application/octet-stream";

/// The types a file's first bytes say, which a server's word or a name doesn't overrule.
fn sniffed(head: &[u8]) -> Option<&'static str> {
    let starts = |magic: &[u8]| head.starts_with(magic);
    let text = String::from_utf8_lossy(head);
    let text = text
        .trim_start_matches('\u{feff}')
        .trim_start()
        .to_lowercase();
    if starts(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if starts(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if starts(b"GIF87a") || starts(b"GIF89a") {
        Some("image/gif")
    } else if starts(b"RIFF") && head.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else if matches!(head.get(4..12), Some(b"ftypavif" | b"ftypavis")) {
        Some("image/avif")
    } else if starts(b"%PDF-") {
        Some("application/pdf")
    } else if starts(b"\x1f\x8b") {
        Some("application/gzip")
    } else if starts(b"PK\x03\x04") {
        Some("application/zip")
    } else if text.starts_with("<!doctype html") || text.starts_with("<html") {
        Some("text/html")
    } else {
        None
    }
}

/// Types that are zip archives inside, which their first bytes can't tell apart.
const ZIPPED: [&str; 3] = [
    "application/zip",
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
];

/// Whether a file whose first bytes are `head` (and say `sniffed`) can be of the type `claimed`:
/// one its first bytes would say must be what they say.
fn fits(claimed: &str, head: &[u8], sniffed: Option<&str>) -> bool {
    if ZIPPED.contains(&claimed) {
        return sniffed == Some("application/zip");
    }
    if claimed == "image/svg+xml" {
        let text = String::from_utf8_lossy(head);
        return text
            .trim_start_matches('\u{feff}')
            .trim_start()
            .starts_with('<');
    }
    let checked = [
        "image/png",
        "image/jpeg",
        "image/gif",
        "image/webp",
        "image/avif",
        "application/pdf",
        "application/gzip",
    ];
    !checked.contains(&claimed) || sniffed == Some(claimed)
}

/// A file's type: the one its first bytes say, when they say one; else the one the server's
/// Content-Type says, else the one its `name` says, when the bytes don't contradict it; else
/// just bytes. So a server's error page sent as a picture isn't kept as a picture.
pub(super) fn file_type(content_type: &str, name: &str, head: &[u8]) -> &'static str {
    let sniffed = sniffed(head);
    if let Some(found) = sniffed.filter(|s| *s != "application/zip") {
        return found;
    }
    let declared = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let declared = known_type(&declared);
    let named = Some(mime_for(name)).filter(|m| *m != OCTET_STREAM);
    [declared, named]
        .into_iter()
        .flatten()
        .find(|claimed| fits(claimed, head, sniffed))
        .or(sniffed)
        .unwrap_or(OCTET_STREAM)
}

/// The types a downloaded file is kept as, each with the extension a name without one is
/// given. Others are kept as bytes, with the extension their name has.
const TYPES: [(&str, &str); 26] = [
    ("image/png", "png"),
    ("image/jpeg", "jpg"),
    ("image/gif", "gif"),
    ("image/webp", "webp"),
    ("image/avif", "avif"),
    ("image/svg+xml", "svg"),
    ("application/pdf", "pdf"),
    ("text/plain", "txt"),
    ("text/markdown", "md"),
    ("text/csv", "csv"),
    ("text/tab-separated-values", "tsv"),
    ("application/json", "json"),
    ("application/geo+json", "geojson"),
    ("text/html", "html"),
    ("application/xml", "xml"),
    ("text/xml", "xml"),
    ("application/yaml", "yaml"),
    ("application/zip", "zip"),
    ("application/gzip", "gz"),
    (
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "xlsx",
    ),
    (
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "docx",
    ),
    ("audio/mpeg", "mp3"),
    ("audio/wav", "wav"),
    ("video/mp4", "mp4"),
    ("video/webm", "webm"),
    ("text/x-python", "py"),
];

/// A type a downloaded file may be kept as, from a Content-Type's: one of [`TYPES`], or another
/// plain one, which is kept as bytes.
fn known_type(mime: &str) -> Option<&'static str> {
    if !plain_mime(mime) || mime == OCTET_STREAM {
        return None;
    }
    let mime = match mime {
        "application/x-gzip" => "application/gzip",
        "image/jpg" => "image/jpeg",
        "application/vnd.geo+json" => "application/geo+json",
        "audio/x-wav" | "audio/wave" => "audio/wav",
        other => other,
    };
    TYPES.iter().map(|(t, _)| *t).find(|t| *t == mime)
}

/// `name`, with an extension for `mime` when it has none.
fn with_extension(name: &str, mime: &str) -> String {
    let has_one = name
        .rsplit_once('.')
        .is_some_and(|(stem, extension)| !stem.is_empty() && !extension.is_empty());
    let extension = TYPES.iter().find(|(t, _)| *t == mime).map(|(_, e)| *e);
    match extension {
        Some(extension) if !has_one => format!("{name}.{extension}"),
        _ => name.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

    #[test]
    fn a_file_is_named_as_asked_else_as_the_server_says_else_by_its_path() {
        let url = "https://example.com/data/kalmar%20coast.geojson?v=2";
        assert_eq!(name_from(Some("map.png"), "", url), "map.png");
        assert_eq!(
            name_from(None, r#"attachment; filename="Kalmar.csv""#, url),
            "Kalmar.csv"
        );
        assert_eq!(
            name_from(
                None,
                "attachment; filename=\"plain.csv\"; filename*=UTF-8''L%C3%A4n.csv",
                url
            ),
            "Län.csv"
        );
        assert_eq!(name_from(None, "inline", url), "kalmar coast.geojson");
        // made safe: no folders, not hidden
        assert_eq!(name_from(Some("../../etc/.passwd"), "", url), "passwd");
        assert_eq!(name_from(None, "", "https://example.com/"), "file");
        // a long name is cut in bytes before its extension, however it came: given, from the
        // server, or from the path
        let long = format!("{}.csv", "中".repeat(100));
        let encoded = long
            .bytes()
            .map(|b| format!("%{b:02X}"))
            .collect::<String>();
        for name in [
            name_from(Some(&long), "", url),
            name_from(
                None,
                &format!("attachment; filename*=UTF-8''{encoded}"),
                url,
            ),
            name_from(None, "", &format!("https://example.com/{encoded}")),
        ] {
            assert!(name.len() <= 200 && name.ends_with("中.csv"), "{name}");
        }
    }

    #[test]
    fn a_name_without_an_extension_is_given_one_from_its_type() {
        let url = "https://tile.example.com/export";
        let name = name_from(None, "", url);
        assert_eq!(name, "export");
        assert_eq!(
            with_extension(&name, file_type("image/png", &name, PNG)),
            "export.png"
        );
        assert_eq!(
            with_extension(
                "cities",
                file_type("text/csv; charset=utf-8", "cities", b"a,b")
            ),
            "cities.csv"
        );
        // one it has stays, and bytes of no known type get none
        assert_eq!(with_extension("data.bin", "image/png"), "data.bin");
        assert_eq!(with_extension("blob", OCTET_STREAM), "blob");
    }

    #[test]
    fn a_type_is_what_the_first_bytes_say_whatever_the_server_claims() {
        // a picture sent as bytes, or as something else
        assert_eq!(file_type(OCTET_STREAM, "x", PNG), "image/png");
        assert_eq!(file_type("text/plain", "map.jpg", PNG), "image/png");
        // a server's error page sent as a picture is not a picture
        assert_eq!(
            file_type("image/png", "map.png", b"<!DOCTYPE html><title>404</title>"),
            "text/html"
        );
        assert_eq!(
            file_type("image/png", "map.png", b"Not found"),
            OCTET_STREAM
        );
        // text of a type the bytes can't tell: as the server says, else as named
        assert_eq!(
            file_type("application/geo+json", "x", b"{\"type\":\"F"),
            "application/geo+json"
        );
        assert_eq!(file_type("", "cities.csv", b"name,pop"), "text/csv");
        assert_eq!(file_type("application/x-weird", "x", b"??"), OCTET_STREAM);
        // a spreadsheet is a zip inside; one that isn't is bytes
        let xlsx = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
        assert_eq!(file_type(xlsx, "t.xlsx", b"PK\x03\x04rest"), xlsx);
        assert_eq!(file_type(xlsx, "t.xlsx", b"hello"), OCTET_STREAM);
        assert_eq!(file_type("", "t", b"PK\x03\x04rest"), "application/zip");
        // an SVG is text that starts with a tag
        assert_eq!(
            file_type("image/svg+xml", "a.svg", b"\xef\xbb\xbf <svg "),
            "image/svg+xml"
        );
        assert_eq!(file_type("image/svg+xml", "a.svg", b"{}"), OCTET_STREAM);
    }

    #[test]
    fn settings_set_the_download_limits_within_bounds() {
        let limits = |settings: Value| DownloadLimits::from_settings(settings.as_object().unwrap());
        assert_eq!(limits(json!({})), DownloadLimits::default());
        assert_eq!(
            limits(json!({"downloadMb": 5, "downloadTime": 30, "downloads": 2})),
            DownloadLimits {
                mb: 5,
                time: 30,
                count: 2
            }
        );
        assert_eq!(
            limits(json!({"downloadMb": 0, "downloadTime": 0, "downloads": 0})),
            DownloadLimits {
                mb: 1,
                time: 5,
                count: 1
            }
        );
        assert_eq!(
            limits(json!({"downloadMb": 1e9, "downloadTime": "x", "downloads": 1_000_000})),
            DownloadLimits {
                mb: 50,
                time: 60,
                count: 100
            }
        );
        assert_eq!(DownloadLimits::default().bytes(), 50 << 20);
    }

    #[test]
    fn the_model_is_told_where_the_file_is() {
        let file = Kept {
            name: "map.png".into(),
            hash: "h".into(),
            mime: "image/png",
            size: 245_000,
            url: "https://example.com/map.png".into(),
            path: "/store/h".into(),
        };
        // a workflow takes it by its name among the reply's files, though `/work/in` has a
        // map.png the user attached already
        assert_eq!(
            download_answer(&file, "/work/in/map (2).png", true),
            "Downloaded map.png (image/png, 245 kB) from https://example.com/map.png. Code finds \
             it read-only in /work/in/map (2).png, in this answer and later ones. The user can \
             download it too.\n\ngenerate_image takes map.png by file name, in a slot that takes \
             a picture."
        );
        assert!(!download_answer(&file, "/work/in/map.png", false).contains("generate_image"));
    }

    #[test]
    fn a_file_not_there_is_looked_for_with_the_tools_the_answer_has() {
        let web = |web| Offered {
            web,
            code: true,
            images: false,
        };
        let with_web = no_file_there(web(true));
        assert!(
            with_web.contains("search") && with_web.contains("open"),
            "{with_web}"
        );
        let without = no_file_there(web(false));
        assert_eq!(
            without,
            " Don't guess another path: ask the user for the file's address."
        );
    }
}
