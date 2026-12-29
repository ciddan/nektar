//! Hugging Face's API, as far as Nektar asks it: a repository's commit, the files at that
//! commit with their sizes and SHA-256 (a GGUF is stored with Git LFS, whose `lfs.oid` is its
//! SHA-256), and where a file is fetched.

use std::time::Duration;

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::Value;

use super::files::TreeEntry;
use crate::downloads::ModelError;
use crate::telemetry::http::SendTraced;

/// How long reading a repository's file list may take.
const LIST_TIMEOUT: Duration = Duration::from_secs(30);

/// How long a download may wait for its next bytes.
const READ_TIMEOUT: Duration = Duration::from_secs(60);

/// The most pages of a file list read.
const MAX_PAGES: usize = 50;

/// What a path's parts keep as they are in a URL.
const PATH_PART: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// Hugging Face, or a stand-in for the tests.
pub struct Hub {
    client: reqwest::Client,
    base: String,
    token: Option<String>,
}

/// A repository at one commit.
pub struct Repo {
    pub name: String,
    pub revision: String,
    pub entries: Vec<TreeEntry>,
}

impl Hub {
    pub fn new(base: &str, token: Option<String>) -> Self {
        let client = reqwest::Client::builder()
            .user_agent("nektar")
            .connect_timeout(Duration::from_secs(30))
            .read_timeout(READ_TIMEOUT)
            .build()
            .expect("an HTTP client builds");
        Self {
            client,
            base: base.trim_end_matches('/').to_owned(),
            token: token.filter(|t| !t.trim().is_empty()),
        }
    }

    pub(super) fn get(&self, url: &str) -> reqwest::RequestBuilder {
        let request = self.client.get(url);
        match &self.token {
            Some(token) => request.bearer_auth(token),
            None => request,
        }
    }

    /// Why Hugging Face refused to give `repo`.
    pub(super) fn refused(&self, repo: &str, status: reqwest::StatusCode) -> HubError {
        if matches!(status.as_u16(), 401 | 403 | 404) {
            let hint = if self.token.is_some() {
                "If it's gated, accept its terms on Hugging Face with the account HF_TOKEN is for."
            } else {
                "A gated or private one needs HF_TOKEN set where Nektar starts."
            };
            HubError::Missing(format!(
                "Hugging Face has no repository {repo} that Nektar can read. {hint}"
            ))
        } else {
            HubError::Failed(format!("Hugging Face answered HTTP {status} for {repo}."))
        }
    }

    /// The JSON at `url`, or why not.
    async fn json(&self, repo: &str, url: &str) -> Result<(Value, Option<String>), HubError> {
        let response = self
            .get(url)
            .timeout(LIST_TIMEOUT)
            .send_traced()
            .await
            .map_err(|e| HubError::Failed(format!("Couldn't reach Hugging Face: {e}")))?;
        if !response.status().is_success() {
            return Err(self.refused(repo, response.status()));
        }
        let next = response
            .headers()
            .get_all(reqwest::header::LINK)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find_map(next_link);
        let bytes = response
            .bytes()
            .await
            .map_err(|e| HubError::Failed(format!("Couldn't read Hugging Face's answer: {e}")))?;
        let json = serde_json::from_slice(&bytes)
            .map_err(|_| HubError::Failed("Hugging Face's answer wasn't JSON.".to_owned()))?;
        Ok((json, next))
    }

    /// `repo`'s files at its latest commit.
    pub async fn repo(&self, repo: &str) -> Result<Repo, HubError> {
        let (info, _) = self
            .json(repo, &format!("{}/api/models/{repo}", self.base))
            .await?;
        let revision = info["sha"]
            .as_str()
            .ok_or_else(|| {
                let why = "Hugging Face didn't say which commit the repository is at.";
                HubError::Failed(why.to_owned())
            })?
            .to_owned();
        let entries = self.tree(repo, &revision).await?;
        Ok(Repo {
            name: repo.to_owned(),
            revision,
            entries,
        })
    }

    /// `repo`'s files at `revision`, every page of them.
    pub async fn tree(&self, repo: &str, revision: &str) -> Result<Vec<TreeEntry>, HubError> {
        if !revision.chars().all(|c| c.is_ascii_hexdigit()) || revision.is_empty() {
            return Err(HubError::Invalid(format!("{revision:?} isn't a commit.")));
        }
        let mut url = format!(
            "{}/api/models/{repo}/tree/{revision}?recursive=1",
            self.base
        );
        let mut entries = Vec::new();
        for _ in 0..MAX_PAGES {
            let (page, next) = self.json(repo, &url).await?;
            let page: Vec<TreeEntry> = serde_json::from_value(page).map_err(|_| {
                HubError::Failed("Hugging Face's file list didn't read.".to_owned())
            })?;
            entries.extend(page);
            match next {
                Some(next) => url = next,
                None => return Ok(entries),
            }
        }
        Err(HubError::Failed(format!("{repo} lists too many files.")))
    }

    /// A file's address at a commit.
    pub(super) fn file_url(&self, repo: &str, revision: &str, path: &str) -> String {
        let path: Vec<String> = path
            .split('/')
            .map(|part| utf8_percent_encode(part, PATH_PART).to_string())
            .collect();
        format!("{}/{repo}/resolve/{revision}/{}", self.base, path.join("/"))
    }
}
/// Why Hugging Face didn't give what was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HubError {
    /// what was asked for isn't something a repository has
    Invalid(String),
    /// it has no such repository that Nektar can read: there is none, or it is private or gated
    Missing(String),
    /// it couldn't be reached, or answered something Nektar can't read
    Failed(String),
}

impl HubError {
    /// The HTTP status that says which it is.
    pub fn status(&self) -> StatusCode {
        match self {
            Self::Invalid(_) => StatusCode::BAD_REQUEST,
            Self::Missing(_) => StatusCode::NOT_FOUND,
            Self::Failed(_) => StatusCode::BAD_GATEWAY,
        }
    }
}

impl std::fmt::Display for HubError {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Self::Invalid(why) | Self::Missing(why) | Self::Failed(why)) = self;
        out.write_str(why)
    }
}

impl std::error::Error for HubError {}

impl IntoResponse for HubError {
    fn into_response(self) -> Response {
        crate::json::error(self.status(), self.to_string())
    }
}

impl From<HubError> for ModelError {
    fn from(error: HubError) -> Self {
        ModelError::new(error.status(), error.to_string())
    }
}

/// The next page's address in a `Link` header.
fn next_link(header: &str) -> Option<String> {
    header.split(',').find_map(|link| {
        let (url, params) = link.split_once(';')?;
        params
            .split(';')
            .any(|p| p.trim() == "rel=\"next\"")
            .then(|| {
                url.trim()
                    .trim_start_matches('<')
                    .trim_end_matches('>')
                    .to_owned()
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_next_page_is_in_the_link_header() {
        assert_eq!(
            next_link("<https://huggingface.co/api/x?cursor=abc>; rel=\"next\"").as_deref(),
            Some("https://huggingface.co/api/x?cursor=abc")
        );
        assert_eq!(next_link("<https://a>; rel=\"prev\""), None);
    }
}
