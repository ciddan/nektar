//! What is at an address, fetched for the model: a page's text and links, a file for the sandbox, a
//! data service's JSON.

use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::StatusCode;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use url::Url;

use super::page_text::{self, Link, PageText, markdown_link};
use super::{WebError, WebSearch, is_web_address};
use crate::http::{describe, read_capped};
use crate::telemetry::http::SendTraced;

/// The most of a data service's JSON answer read.
const JSON_MAX_BYTES: usize = 2 << 20;

/// How long a data service has to answer, the whole of it.
const JSON_TIME: Duration = Duration::from_secs(10);

/// The most of a page, or of a text file, read.
const PAGE_MAX_BYTES: usize = 3 << 20;

/// How much of a body is looked at to tell whether it's text.
const SNIFF_BYTES: usize = 8 << 10;

/// How long `open` waits for a page or a text file, the whole of it.
const PAGE_TIME: Duration = Duration::from_secs(10);

/// The share of a page's characters kept for the list of the files it links to: a quarter.
const FILE_LIST_SHARE: usize = 4;

/// How deep a page's elements may nest to be read: the parser's time grows with the square of
/// the depth, and no page that is read nests nearly as deep.
const MOST_NESTING: usize = 512;

/// How much of a file's start [`Downloaded`] keeps, to tell its type by.
pub const HEAD_BYTES: usize = 64;

/// How much of what `open` reads is given.
#[derive(Debug, Clone, Copy)]
pub struct ReadLimits {
    /// the most of a page's text given, in characters, its list of files included
    pub page: usize,
    /// the most of a text file's text given, in characters
    pub text: usize,
}

/// What `open` read at an address.
#[derive(Debug)]
pub struct Page {
    /// where it was in the end, after redirects
    pub url: String,
    /// a page's title
    pub title: String,
    pub read: Read,
    /// its text, cut to fit; a page's ends with the list of files it links to
    pub text: String,
    /// the text was cut
    pub truncated: bool,
    /// how long the text was, in characters, before it was cut
    pub chars: usize,
    /// the whole body was read: one past what `open` reads is longer than `chars` says
    pub whole: bool,
    /// a page's links, in its order
    pub links: Vec<Link>,
}

/// What a body is, told by its type and its first bytes.
#[derive(Debug, Clone, PartialEq)]
pub enum Read {
    /// a web page, read as its text and links
    Html,
    /// text of any other kind, given as it is
    Text,
    /// anything else, a PDF too: not read, only told
    File {
        /// its Content-Type, as the server sent it
        content_type: String,
        /// its size, when the server said it
        size: Option<u64>,
        /// its first bytes, to tell its type by
        head: Vec<u8>,
    },
}

impl Page {
    /// As `/web/page` answers it.
    pub fn to_json(&self) -> Value {
        let (kind, file) = match &self.read {
            Read::Html => ("page", Value::Null),
            Read::Text => ("text", Value::Null),
            Read::File {
                content_type, size, ..
            } => ("file", json!({"contentType": content_type, "size": size})),
        };
        let links: Vec<Value> = self
            .links
            .iter()
            .map(|link| json!({"text": link.text, "url": link.url, "file": link.file}))
            .collect();
        json!({
            "url": self.url,
            "title": self.title,
            "kind": kind,
            "text": self.text,
            "truncated": self.truncated,
            "chars": self.chars,
            "whole": self.whole,
            "links": links,
            "file": file,
        })
    }
}

/// A file downloaded for the sandbox, in a temporary file until it's kept.
#[derive(Debug)]
pub struct Downloaded {
    /// where it came from in the end, after redirects
    pub url: String,
    /// its Content-Type, as the server sent it
    pub content_type: String,
    /// its Content-Disposition, which may name it
    pub disposition: String,
    pub size: u64,
    /// its SHA-256, as the store keeps it by
    pub hash: String,
    /// its first bytes, to tell its type by
    pub head: Vec<u8>,
    /// the bytes, gone when this is dropped
    pub file: tempfile::NamedTempFile,
}

impl WebSearch {
    /// Fetches `address` for the model: an http or https link with no user name or password
    /// in it, at a public address, with no cookies or credentials. Answers the response when
    /// the server answered 2xx; [`WebError::Missing`] for 404 and 410.
    async fn fetch(
        &self,
        address: &str,
        accept: &str,
        time: Duration,
    ) -> Result<reqwest::Response, WebError> {
        let url = Url::parse(address.trim())
            .ok()
            .filter(|url| is_web_address(url.as_str()))
            .ok_or_else(|| WebError::BadRequest("http and https links only".into()))?;
        if !url.username().is_empty() || url.password().is_some() {
            return Err(WebError::BadRequest(
                "a link with a user name or password in it".into(),
            ));
        }
        self.check(&url).await?;
        let response = self
            .pages
            .get(url)
            .header("Accept", accept)
            .timeout(time)
            .send_traced()
            .await
            .map_err(|error| failed(&error, time))?;
        let status = response.status();
        if status == StatusCode::NOT_FOUND || status == StatusCode::GONE {
            return Err(WebError::Missing(format!("the server answered {status}")));
        }
        if !status.is_success() {
            return Err(WebError::Failed(format!("the server answered {status}")));
        }
        Ok(response)
    }

    /// What is at `address`, read for the model within `limits`: a page's readable text (its
    /// `<article>` or `<main>` when it has one, else the whole body, without scripts and
    /// navigation) with its links, a text file as it is, or, for anything else (a PDF, a
    /// picture, an archive), what it is.
    pub async fn page(&self, address: &str, limits: ReadLimits) -> Result<Page, WebError> {
        let response = self
            .fetch(address, "text/html, */*;q=0.8", PAGE_TIME)
            .await?;
        let content_type = header_text(&response, "content-type");
        let url = response.url().clone();
        let size = response.content_length();
        let mut stream = response.bytes_stream();
        let mut body = Vec::new();
        let mut ended = read_into(&mut stream, &mut body, SNIFF_BYTES, PAGE_TIME).await?;
        let head = &body[..body.len().min(SNIFF_BYTES)];
        let kind = body_kind(&content_type, head, ended && head.len() == body.len());
        let mut page = Page {
            url: url.to_string(),
            title: String::new(),
            read: kind.clone(),
            text: String::new(),
            truncated: false,
            chars: 0,
            whole: true,
            links: Vec::new(),
        };
        if let Read::File { .. } = kind {
            page.read = Read::File {
                content_type,
                size,
                head: body.into_iter().take(HEAD_BYTES).collect(),
            };
            return Ok(page);
        }
        if !ended {
            ended = read_into(&mut stream, &mut body, PAGE_MAX_BYTES, PAGE_TIME).await?;
        }
        // what's past the most read is left unread, and the text said to be longer
        page.whole = ended && body.len() <= PAGE_MAX_BYTES;
        body.truncate(PAGE_MAX_BYTES);
        let (text, max) = if kind == Read::Html {
            let html = decode(&body, &content_type);
            if page_text::nesting(&html) > MOST_NESTING {
                return Err(WebError::Failed(format!(
                    "its elements nest more than {MOST_NESTING} deep, too deep to read"
                )));
            }
            // parsing a large page takes a while: off the threads that answer requests
            let address = url.clone();
            let read = tokio::task::spawn_blocking(move || PageText::of(&html, &address))
                .await
                .map_err(|_| WebError::Failed("the page couldn't be read".into()))?;
            let main = if read.main.trim().chars().count() > 600 {
                read.main
            } else {
                read.all
            };
            page.title = read.title.trim().chars().take(200).collect();
            page.links = read.links;
            (tidy(&main), limits.page)
        } else {
            // a text file as it is: its spaces, tabs and indents are part of what it says
            let text = decode(&body, &content_type).replace("\r\n", "\n");
            (text.trim_matches('\n').to_owned(), limits.text)
        };
        page.chars = text.chars().count();
        let files = if kind == Read::Html {
            file_list(&page.links, max / FILE_LIST_SHARE)
        } else {
            String::new()
        };
        let room = max.saturating_sub(files.chars().count());
        page.truncated = page.chars > room || !page.whole;
        page.text = cut_text(&text, room) + &files;
        Ok(page)
    }

    /// Downloads the file at `address` into a temporary file in `folder`, for the sandbox's
    /// code: fetched as [`page`](Self::page) fetches. Gives up past `max_bytes`, or after
    /// `time`.
    pub async fn download(
        &self,
        address: &str,
        folder: &Path,
        max_bytes: u64,
        time: Duration,
    ) -> Result<Downloaded, WebError> {
        let fetch = async {
            let response = self.fetch(address, "*/*", time).await?;
            if response.content_length().is_some_and(|n| n > max_bytes) {
                return Err(too_large(max_bytes));
            }
            let content_type = header_text(&response, "content-type");
            let disposition = header_text(&response, "content-disposition");
            let final_url = response.url().to_string();

            let file = tempfile::NamedTempFile::new_in(folder).map_err(WebError::failed)?;
            let mut out = tokio::fs::File::from_std(file.reopen().map_err(WebError::failed)?);
            let mut hash = Sha256::new();
            let mut size = 0u64;
            let mut head = Vec::new();
            let mut stream = response.bytes_stream();
            while let Some(piece) = stream.next().await {
                let piece = piece.map_err(|error| failed(&error, time))?;
                size += piece.len() as u64;
                if size > max_bytes {
                    return Err(too_large(max_bytes));
                }
                if head.len() < HEAD_BYTES {
                    let wanted = (HEAD_BYTES - head.len()).min(piece.len());
                    head.extend_from_slice(&piece[..wanted]);
                }
                hash.update(&piece);
                out.write_all(&piece).await.map_err(WebError::failed)?;
            }
            out.flush().await.map_err(WebError::failed)?;
            out.sync_all().await.map_err(WebError::failed)?;
            if size == 0 {
                return Err(WebError::Failed("the file is empty".into()));
            }
            Ok(Downloaded {
                url: final_url,
                content_type,
                disposition,
                size,
                hash: hex::encode(hash.finalize()),
                head,
                file,
            })
        };
        // the request's own timeout covers the body too; this, the time to write it
        tokio::time::timeout(time + Duration::from_secs(5), fetch)
            .await
            .unwrap_or_else(|_| Err(timed_out(time)))
    }

    /// Asks a data service for JSON at `address`, fetched as [`page`](Self::page) fetches:
    /// what it answered, read whole.
    pub async fn json(&self, address: &str) -> Result<Value, WebError> {
        let response = self.fetch(address, "application/json", JSON_TIME).await?;
        let body = read_capped(response, JSON_MAX_BYTES + 1)
            .await
            .map_err(WebError::failed)?;
        if body.len() > JSON_MAX_BYTES {
            return Err(WebError::Failed("the service's answer was too long".into()));
        }
        serde_json::from_slice(&body)
            .map_err(|_| WebError::Failed("the service's answer wasn't JSON".into()))
    }
}

/// What a body is, by its first bytes `head` and its type: a web page by its type or its start;
/// else text when its type says so (`text/*`, or a charset this server knows) or it reads as
/// UTF-8, and it has no NUL in it, unless it's UTF-16; else a file. A PDF is a file: its text
/// is read by code in the sandbox, which bounds the time and memory a crafted one may take.
/// `ended`: `head` is the whole body.
fn body_kind(content_type: &str, head: &[u8], ended: bool) -> Read {
    let start = String::from_utf8_lossy(&head[..head.len().min(64)]);
    let start = start
        .trim_start_matches('\u{feff}')
        .trim_start()
        .to_ascii_lowercase();
    let mime = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let encoding = charset(content_type);
    let utf16 = head.starts_with(&[0xff, 0xfe])
        || head.starts_with(&[0xfe, 0xff])
        || encoding.is_some_and(|e| e == encoding_rs::UTF_16LE || e == encoding_rs::UTF_16BE);
    let file = Read::File {
        content_type: content_type.to_owned(),
        size: None,
        head: Vec::new(),
    };
    if head.starts_with(b"%PDF-") || (head.contains(&0) && !utf16) {
        file
    } else if mime.contains("html")
        || start.starts_with("<!doctype html")
        || start.starts_with("<html")
    {
        Read::Html
    } else if utf16 || mime.starts_with("text/") || encoding.is_some() || utf8_text(head, ended) {
        Read::Text
    } else {
        file
    }
}

/// The encoding a Content-Type's charset names, when this server knows it: `charset=binary`
/// names none.
fn charset(content_type: &str) -> Option<&'static encoding_rs::Encoding> {
    content_type
        .split(';')
        .filter_map(|part| {
            let (name, value) = part.split_once('=')?;
            name.trim()
                .eq_ignore_ascii_case("charset")
                .then(|| value.trim().trim_matches('"'))
        })
        .find_map(|label| encoding_rs::Encoding::for_label(label.as_bytes()))
}

/// Whether `head` reads as UTF-8 text: nothing that isn't UTF-8 but a character cut at its
/// end, when it isn't the whole body.
fn utf8_text(head: &[u8], ended: bool) -> bool {
    match std::str::from_utf8(head) {
        Ok(_) => true,
        Err(error) => !ended && error.error_len().is_none(),
    }
}

/// `text` cut to `most` characters, and back to before a link whose address the cut would
/// split: half an address leads nowhere.
fn cut_text(text: &str, most: usize) -> String {
    let mut cut: String = text.chars().take(most).collect();
    if cut.len() < text.len()
        && let Some(address) = cut.rfind("](")
        && !cut[address..].contains(')')
        && let Some(open) = cut[..address].rfind('[')
    {
        cut.truncate(open);
    }
    cut
}

/// The list of the files a page links to, to follow its text: each once, as `[words](address)`
/// on a line of its own, within `most` characters, saying how many more there are.
fn file_list(links: &[Link], most: usize) -> String {
    let mut seen = HashSet::new();
    let files: Vec<&Link> = links
        .iter()
        .filter(|link| link.file && seen.insert(link.url.as_str()))
        .collect();
    if files.is_empty() {
        return String::new();
    }
    let mut list = "\n\nFiles linked from this page:".to_owned();
    let mut listed = 0;
    for link in &files {
        let line = format!("\n{}", markdown_link(&link.text, &link.url));
        // room kept for the line that says how many are left out; a line too long for what's
        // left is left out, and the ones after it still listed
        if list.chars().count() + line.chars().count() + 40 > most {
            continue;
        }
        list.push_str(&line);
        listed += 1;
    }
    if listed == 0 {
        return String::new();
    }
    if listed < files.len() {
        list.push_str(&format!("\n(and {} more)", files.len() - listed));
    }
    list
}

/// A header's value, as text; empty when there's none.
fn header_text(response: &reqwest::Response, name: &str) -> String {
    response
        .headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned()
}

/// Reads `stream` into `body` until it has at least `most` bytes, or the stream ends: answers
/// whether it ended. What it read past `most` stays, for a later call to go on after it.
async fn read_into<S>(
    stream: &mut S,
    body: &mut Vec<u8>,
    most: usize,
    time: Duration,
) -> Result<bool, WebError>
where
    S: futures_util::Stream<Item = reqwest::Result<bytes::Bytes>> + Unpin,
{
    while body.len() < most {
        match stream.next().await {
            None => return Ok(true),
            Some(piece) => body.extend_from_slice(&piece.map_err(|error| failed(&error, time))?),
        }
    }
    Ok(false)
}

fn too_large(max_bytes: u64) -> WebError {
    WebError::Failed(format!(
        "the file is larger than {}",
        crate::fetch::limit_text(max_bytes)
    ))
}

fn timed_out(time: Duration) -> WebError {
    WebError::Failed(format!(
        "it took longer than {}",
        crate::sandbox::spoken(time)
    ))
}

/// Why a request failed: it took too long, or the network's own reason.
pub(super) fn failed(error: &reqwest::Error, time: Duration) -> WebError {
    if error.is_timeout() {
        timed_out(time)
    } else {
        WebError::Failed(describe(error))
    }
}

/// Text in the charset its Content-Type names, UTF-8 when it names none.
fn decode(raw: &[u8], content_type: &str) -> String {
    // a byte-order mark, when there is one, says it before the charset does
    charset(content_type)
        .unwrap_or(encoding_rs::UTF_8)
        .decode(raw)
        .0
        .into_owned()
}

/// Runs of spaces as one, and no blank lines.
pub(super) fn tidy(text: &str) -> String {
    text.split('\n')
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_body_is_is_told_by_its_bytes_and_type() {
        let kind = |content_type: &str, head: &[u8]| body_kind(content_type, head, true);
        // a PDF is a file, whatever it's sent as: code reads it in the sandbox
        let pdf = |content_type| matches!(kind(content_type, b"%PDF-1.7\n"), Read::File { .. });
        assert!(pdf("application/pdf") && pdf("text/plain") && pdf(""));
        assert_eq!(kind("text/html; charset=utf-8", b"<p>hi"), Read::Html);
        assert_eq!(kind("", b"\xef\xbb\xbf <!DOCTYPE html><html>"), Read::Html);
        // text of any type: as the type says, or as its bytes read
        assert_eq!(kind("text/csv", b"name,pop\nKalmar,41000"), Read::Text);
        assert_eq!(
            kind("application/geo+json", b"{\"type\":\"Feature\"}"),
            Read::Text
        );
        assert_eq!(kind("application/x-weird", "Län\n".as_bytes()), Read::Text);
        assert_eq!(
            kind("application/x-weird; charset=latin1", b"L\xe4n"),
            Read::Text
        );
        assert!(matches!(
            kind("image/png", b"\x89PNG\r\n\x1a\n\0\0"),
            Read::File { .. }
        ));
        assert!(matches!(
            kind("application/zip", b"PK\x03\x04\x14\0"),
            Read::File { .. }
        ));
        assert!(matches!(kind("", b"L\xe4n"), Read::File { .. }));
        // a charset this server doesn't know, or a NUL, makes no text of a file
        let file =
            |content_type: &str, head: &[u8]| matches!(kind(content_type, head), Read::File { .. });
        assert!(file(
            "application/zip; charset=binary",
            b"PK\x03\x04\x14\0\0\0"
        ));
        assert!(file("text/plain", b"ab\0\0cd"));
        assert_eq!(
            kind("application/x-weird; CHARSET=\"UTF-8\"", b"\xff"),
            Read::Text
        );
        // UTF-16, which has NULs, by its byte-order mark or its charset
        assert_eq!(kind("", b"\xff\xfeK\0a\0"), Read::Text);
        assert_eq!(kind("text/csv; charset=utf-16le", b"K\0a\0"), Read::Text);
        // a character cut where the first bytes end is still text, unless the body ends there
        let cut = &"ä".as_bytes()[..1];
        assert_eq!(body_kind("", &[b"abc", cut].concat(), false), Read::Text);
        assert!(matches!(
            body_kind("", &[b"abc", cut].concat(), true),
            Read::File { .. }
        ));
    }

    #[test]
    fn a_page_lists_the_files_it_links_to_within_its_share() {
        let link = |text: &str, url: &str, file: bool| Link {
            text: text.into(),
            url: url.into(),
            file,
        };
        let links = [
            link("About", "https://example.com/about", false),
            link("The data", "https://example.com/data.csv", true),
            link("Again", "https://example.com/data.csv", true),
            link("The map", "https://example.com/map.geojson", true),
        ];
        assert_eq!(
            file_list(&links, 1000),
            "\n\nFiles linked from this page:\n[The data](https://example.com/data.csv)\n\
             [The map](https://example.com/map.geojson)"
        );
        // past its share, the rest are counted
        let short = file_list(&links, 130);
        assert!(short.ends_with("\n(and 1 more)"), "{short}");
        assert!(short.contains("data.csv") && !short.contains("map.geojson"));
        assert_eq!(file_list(&links[..1], 1000), "");
        // one too long to list leaves the others listed
        let long = format!("https://example.com/signed.csv?{}", "x".repeat(300));
        let links = [link("Signed", &long, true), links[3].clone()];
        let list = file_list(&links, 250);
        assert_eq!(
            list,
            "\n\nFiles linked from this page:\n[The map](https://example.com/map.geojson)\n(and 1 \
             more)"
        );
    }

    #[test]
    fn a_text_is_cut_before_an_address_it_would_split() {
        let text = "See [the table](https://example.com/towns.csv) for more.";
        assert_eq!(cut_text(text, 30), "See ");
        assert_eq!(
            cut_text(text, 50),
            "See [the table](https://example.com/towns.csv) for"
        );
        assert_eq!(cut_text("[a](b", 100), "[a](b");
    }

    #[test]
    fn charsets() {
        assert_eq!(decode(b"caf\xe9", "text/html; charset=ISO-8859-1"), "café");
        assert_eq!(decode("café".as_bytes(), "text/html"), "café");
    }
}
