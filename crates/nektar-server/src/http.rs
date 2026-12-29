//! What the requests to other services have in common (ComfyUI, Hugging Face, Kokoro, RunPod and
//! a pod's AI Toolkit, web search): a JSON body, an answer read whole, an answer read up to a
//! limit, and an error in words. What each says of a request that came to nothing is its own.

use std::error::Error;

use axum::http::{StatusCode, header};
use bytes::Bytes;
use futures_util::StreamExt;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// An error and its causes, for a message: reqwest's own says only which request failed.
pub fn describe(error: &dyn Error) -> String {
    let mut message = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let cause_text = cause.to_string();
        if !message.contains(&cause_text) {
            message += &format!(": {cause_text}");
        }
        source = cause.source();
    }
    message
}

/// A JSON body for `reqwest`, whose own feature for it isn't built in.
pub trait JsonBody {
    fn json_body(self, body: &Value) -> Self;
}

impl JsonBody for reqwest::RequestBuilder {
    fn json_body(self, body: &Value) -> Self {
        self.header(header::CONTENT_TYPE, "application/json")
            .body(body.to_string())
    }
}

/// An answer, read whole.
pub struct Answer {
    pub status: StatusCode,
    pub body: Bytes,
}

/// An answer that didn't come.
#[derive(Debug)]
pub enum Lost {
    /// the request wasn't answered
    Unanswered(reqwest::Error),
    /// the answer broke off
    BrokeOff(reqwest::Error),
}

impl Lost {
    pub fn into_error(self) -> reqwest::Error {
        match self {
            Lost::Unanswered(error) | Lost::BrokeOff(error) => error,
        }
    }
}

impl Answer {
    /// The answer to a request `sent`, whatever its status.
    pub async fn of(sent: reqwest::Result<reqwest::Response>) -> Result<Self, Lost> {
        let response = sent.map_err(Lost::Unanswered)?;
        let status = response.status();
        let body = response.bytes().await.map_err(Lost::BrokeOff)?;
        Ok(Answer { status, body })
    }

    /// It did what was asked.
    pub fn is_ok(&self) -> bool {
        self.status.is_success()
    }

    /// The JSON it is, as `T`.
    pub fn json<T: DeserializeOwned>(&self) -> serde_json::Result<T> {
        serde_json::from_slice(&self.body)
    }

    /// The JSON it is, or null: for an answer whose parts are looked for one by one.
    pub fn value(&self) -> Value {
        self.json().unwrap_or(Value::Null)
    }
}

/// The body of the answer to a request `sent`; an error status is an error.
pub async fn ok_body(sent: reqwest::Result<reqwest::Response>) -> reqwest::Result<Bytes> {
    sent.and_then(reqwest::Response::error_for_status)?
        .bytes()
        .await
}

/// An answer's body, up to `most` bytes: the rest is left unread.
pub async fn read_capped(response: reqwest::Response, most: usize) -> reqwest::Result<Vec<u8>> {
    let mut body = Vec::new();
    let mut pieces = response.bytes_stream();
    while let Some(piece) = pieces.next().await {
        body.extend_from_slice(&piece?);
        if body.len() >= most {
            body.truncate(most);
            break;
        }
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use fake_flm::{Broken, BrokenService};

    use super::*;

    async fn ask(how: Broken) -> reqwest::Result<reqwest::Response> {
        let service = BrokenService::start(how).unwrap();
        reqwest::Client::new().get(service.url()).send().await
    }

    #[test]
    fn an_error_is_said_with_its_causes_each_once() {
        #[derive(Debug)]
        struct Failed(&'static str, Option<Box<Failed>>);
        impl std::fmt::Display for Failed {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.0)
            }
        }
        impl Error for Failed {
            fn source(&self) -> Option<&(dyn Error + 'static)> {
                self.1.as_deref().map(|cause| cause as _)
            }
        }
        let cause = |text, cause| Some(Box::new(Failed(text, cause)));
        let error = Failed(
            "no answer: refused",
            cause("refused", cause("port closed", None)),
        );
        assert_eq!(describe(&error), "no answer: refused: port closed");
    }

    #[tokio::test]
    async fn an_answer_is_read_whatever_its_status_and_one_that_breaks_off_is_lost() {
        let answer = Answer::of(ask(Broken::Answers(500, r#"{"a": 1}"#)).await).await;
        let answer = answer.unwrap();
        assert!(!answer.is_ok());
        assert_eq!(answer.value()["a"], 1);
        let answer = Answer::of(ask(Broken::Answers(200, "<html>")).await).await;
        let answer = answer.unwrap();
        assert!(answer.is_ok() && answer.json::<Value>().is_err());
        assert_eq!(answer.value(), Value::Null);

        let lost = Answer::of(ask(Broken::HangsUp).await).await;
        assert!(matches!(lost, Err(Lost::Unanswered(_))));
        let lost = Answer::of(ask(Broken::BreaksOff).await).await;
        assert!(matches!(lost, Err(Lost::BrokeOff(_))));

        assert!(ok_body(ask(Broken::Answers(500, "x")).await).await.is_err());
        let body = ok_body(ask(Broken::Answers(200, "x")).await).await;
        assert_eq!(body.unwrap(), "x");
    }

    #[tokio::test]
    async fn a_body_is_read_up_to_its_limit() {
        for (most, read) in [(3, "a b"), (5, "a bcd"), (6, "a bcd")] {
            let response = ask(Broken::Answers(200, "a bcd")).await.unwrap();
            assert_eq!(read_capped(response, most).await.unwrap(), read.as_bytes());
        }
        // one that breaks off past the limit is no failure: the rest isn't wanted
        let response = ask(Broken::BreaksOff).await.unwrap();
        assert_eq!(read_capped(response, 4).await.unwrap(), b"{\"ha");
        let response = ask(Broken::BreaksOff).await.unwrap();
        assert!(read_capped(response, 100).await.is_err());
    }
}
