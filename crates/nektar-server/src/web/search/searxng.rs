//! SearXNG: what it is asked, and what is read of its answers.

use std::collections::BTreeMap;
use std::time::Duration;

use reqwest::StatusCode;
use serde_json::{Value, json};
use url::Url;

use super::{SafeSearch, clean};
use crate::telemetry::http::SendTraced;
use crate::web::{WebError, WebSearch, is_web_address};

impl WebSearch {
    /// SearXNG's `/config`: its engines among the rest. None when it doesn't answer.
    pub(super) async fn searx_config(&self) -> Option<Value> {
        if self.searx.is_empty() {
            return None;
        }
        let body = self
            .client
            .get(format!("{}/config", self.searx))
            .timeout(Duration::from_secs(5))
            .send_traced()
            .await
            .ok()?
            .error_for_status()
            .ok()?
            .bytes()
            .await
            .ok()?;
        serde_json::from_slice(&body).ok()
    }

    pub(super) async fn searx_answers(&self) -> bool {
        if self.searx.is_empty() {
            return false;
        }
        let health = self
            .client
            .get(format!("{}/healthz", self.searx))
            .timeout(Duration::from_secs(3))
            .send_traced()
            .await;
        health.is_ok_and(|r| r.status() == StatusCode::OK)
    }

    /// Whether pictures can be searched for: SearXNG is set and answers. DuckDuckGo, the
    /// fallback, searches pages alone.
    pub async fn searches_images(&self) -> bool {
        self.searx_answers().await
    }

    /// The pictures on page `pageno` of SearXNG's answer, from these `engines`.
    pub(super) async fn searx_pictures(
        &self,
        query: &str,
        engines: &[String],
        safe: SafeSearch,
        pageno: usize,
    ) -> Result<Vec<Value>, WebError> {
        let mut url = Url::parse(&format!("{}/search", self.searx)).map_err(WebError::failed)?;
        // the engines named always: Nektar's defaults aren't SearXNG's. Without `categories`: with
        // it, SearXNG asks every image engine it has on besides, those turned off here too
        url.query_pairs_mut()
            .append_pair("q", query)
            .append_pair("format", "json")
            .append_pair("language", "all")
            .append_pair("safesearch", &safe.level().to_string())
            .append_pair("engines", &engines.join(","));
        let (data, unresponsive) = self.searx_page(url, pageno).await?;
        let rows = image_rows(&data);
        match unanswered(engines, &unresponsive) {
            Some(error) if rows.is_empty() => Err(error),
            _ => Ok(rows),
        }
    }

    /// Page `pageno` of SearXNG's answer to the search at `url`, and the engines that didn't
    /// answer. Settings is told of the first page alone: later ones ask only the engines that
    /// have more than one, which says nothing of the others.
    async fn searx_page(
        &self,
        mut url: Url,
        pageno: usize,
    ) -> Result<(Value, Vec<Value>), WebError> {
        if pageno > 1 {
            url.query_pairs_mut()
                .append_pair("pageno", &pageno.to_string());
        }
        let data = self.searx_json(url).await?;
        let (by_engine, unresponsive) = tally(&data);
        if pageno == 1 {
            self.remember("searxng", by_engine, unresponsive.clone());
        }
        Ok((data, unresponsive))
    }

    /// SearXNG's answer to a search, as JSON; or the status it answered with in place of one.
    async fn searx_json(&self, url: Url) -> Result<Value, WebError> {
        let request = self.client.get(url).timeout(Duration::from_secs(15));
        let response = request.send_traced().await.map_err(WebError::failed)?;
        let status = response.status();
        if !status.is_success() {
            let why = if status == StatusCode::TOO_MANY_REQUESTS {
                ": it or one of its search engines limits how often it is asked"
            } else {
                ""
            };
            return Err(WebError::Failed(format!("SearXNG answered {status}{why}")));
        }
        let body = response.bytes().await.map_err(WebError::failed)?;
        serde_json::from_slice(&body).map_err(WebError::failed)
    }

    pub(super) async fn searx(
        &self,
        query: &str,
        engines: Option<&[String]>,
        pageno: usize,
    ) -> Result<(Vec<Value>, Vec<Value>), WebError> {
        let mut url = Url::parse(&format!("{}/search", self.searx)).map_err(WebError::failed)?;
        url.query_pairs_mut()
            .append_pair("q", query)
            .append_pair("format", "json")
            .append_pair("language", "all");
        if let Some(engines) = engines {
            url.query_pairs_mut()
                .append_pair("engines", &engines.join(","));
        }
        let (data, unresponsive) = self.searx_page(url, pageno).await?;
        let failed = unanswered(engines.unwrap_or_default(), &unresponsive);

        let mut results = Vec::new();
        for result in data["results"].as_array().into_iter().flatten() {
            let Some(url) = result["url"].as_str().filter(|u| is_web_address(u)) else {
                continue;
            };
            let date: String = result["publishedDate"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(10)
                .collect();
            results.push(json!({
                "title": clean(result["title"].as_str().unwrap_or(""), 160),
                "url": url,
                "snippet": clean(result["content"].as_str().unwrap_or(""), 320),
                "engine": result["engine"],
                "date": if date.is_empty() { Value::Null } else { Value::String(date) },
            }));
        }
        let answers = data["answers"]
            .as_array()
            .into_iter()
            .flatten()
            .take(2)
            .map(|a| match a {
                Value::String(text) => json!(text),
                other => json!(other["answer"].as_str().unwrap_or("")),
            })
            .collect::<Vec<_>>();
        match failed {
            Some(error) if results.is_empty() && answers.is_empty() => Err(error),
            _ => Ok((results, answers)),
        }
    }
}

/// Why a search of `engines` found nothing, when they are one engine that didn't answer.
fn unanswered(engines: &[String], unresponsive: &[Value]) -> Option<WebError> {
    let [engine] = engines else { return None };
    let failed = unresponsive.iter().find(|u| u["name"] == engine.as_str())?;
    let why = match failed["reason"].as_str() {
        Some(reason) if !reason.is_empty() => format!(": {reason}"),
        _ => String::new(),
    };
    Some(WebError::Failed(format!("{engine} didn't answer{why}")))
}

/// What a SearXNG search got from each engine, by name, and the engines that didn't answer,
/// with why, for Settings' line about the last search.
fn tally(data: &Value) -> (BTreeMap<String, usize>, Vec<Value>) {
    let mut by_engine = BTreeMap::new();
    for result in data["results"].as_array().into_iter().flatten() {
        let named = result["engines"].as_array().cloned();
        for engine in named.unwrap_or_else(|| vec![result["engine"].clone()]) {
            if let Some(engine) = engine.as_str() {
                *by_engine.entry(engine.to_owned()).or_insert(0) += 1;
            }
        }
    }
    // each as [name, why]
    let unresponsive = data["unresponsive_engines"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|pair| {
            let name = pair[0].as_str()?;
            Some(json!({"name": name, "reason": pair[1].as_str().unwrap_or("")}))
        })
        .collect();
    (by_engine, unresponsive)
}

/// An address SearXNG gives for a picture, made whole: one that leaves out its scheme
/// (`//host/path`) is https. None for any that isn't a web address.
fn picture_address(value: &Value) -> Option<String> {
    let given = value.as_str()?.trim();
    let whole = match given.strip_prefix("//") {
        Some(rest) => format!("https://{rest}"),
        None => given.to_owned(),
    };
    is_web_address(&whole).then_some(whole)
}

/// A picture's size as SearXNG's `resolution` says it, "1920 x 1080" or "1920×1080".
fn resolution(text: &str) -> Option<[u32; 2]> {
    let (width, height) = text.split_once(['x', 'X', '×'])?;
    let number = |part: &str| part.trim().parse::<u32>().ok().filter(|n| *n > 0);
    Some([number(width)?, number(height)?])
}

/// The pictures of SearXNG's answer to an image search: those with a picture at a web address,
/// and the page it's on.
fn image_rows(data: &Value) -> Vec<Value> {
    let mut rows = Vec::new();
    for result in data["results"].as_array().into_iter().flatten() {
        let (Some(image), Some(page)) = (
            picture_address(&result["img_src"]),
            picture_address(&result["url"]),
        ) else {
            continue;
        };
        let thumb = picture_address(&result["thumbnail_src"]).unwrap_or_else(|| image.clone());
        let size = result["resolution"].as_str().and_then(resolution);
        rows.push(json!({
            "title": clean(result["title"].as_str().unwrap_or(""), 160),
            "page": page,
            "image": image,
            "thumb": thumb,
            "width": size.map(|[w, _]| w),
            "height": size.map(|[_, h]| h),
            "format": result["img_format"].as_str().map(|f| clean(f, 20)),
            "engine": result["engine"],
        }));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_results_keep_those_with_a_picture_and_its_page() {
        let data = json!({"results": [
            {"title": "Kalmar  slott", "url": "https://example.com/kalmar",
             "img_src": "https://example.com/k.jpg", "thumbnail_src": "//thumbs.example/k.jpg",
             "resolution": "1600 x 1067", "img_format": "jpeg", "engine": "bing images"},
            {"title": "no picture", "url": "https://example.com/none", "engine": "x"},
            {"title": "a data picture", "url": "https://example.com/d", "img_src": "data:image/png;base64,AAAA"},
            {"title": "no page", "img_src": "https://example.com/p.png"},
            {"title": "no thumbnail", "url": "https://example.com/t", "img_src": "https://example.com/t.png",
             "resolution": "640×480", "engine": "wikicommons.images"},
        ]});
        let rows = image_rows(&data);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["title"], "Kalmar slott");
        assert_eq!(rows[0]["thumb"], "https://thumbs.example/k.jpg");
        assert_eq!(
            (rows[0]["width"].clone(), rows[0]["height"].clone()),
            (json!(1600), json!(1067))
        );
        assert_eq!(rows[0]["format"], "jpeg");
        // with no thumbnail, the picture is its own
        assert_eq!(rows[1]["thumb"], "https://example.com/t.png");
        assert_eq!(rows[1]["width"], 640);

        assert_eq!(resolution("1920 x 1080"), Some([1920, 1080]));
        assert_eq!(resolution("0 x 10"), None);
        assert_eq!(resolution("large"), None);
    }

    #[test]
    fn one_engine_that_didn_t_answer_says_why() {
        let failed = [json!({"name": "brave", "reason": "too many requests"})];
        let why = |engines: &[String]| match unanswered(engines, &failed) {
            Some(WebError::Failed(why)) => Some(why),
            _ => None,
        };
        assert_eq!(
            why(&["brave".into()]).as_deref(),
            Some("brave didn't answer: too many requests")
        );
        assert_eq!(why(&["bing".into()]), None);
        assert_eq!(why(&["bing".into(), "brave".into()]), None);
    }
}
