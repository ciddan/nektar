//! What the stand-ins are made of: a server in the background, and a record of what it was asked.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse as _, Response};
use bytes::Bytes;
use serde_json::Value;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

/// A server on this machine, answering in the background until dropped.
#[derive(Debug)]
pub struct Served {
    pub addr: SocketAddr,
    task: JoinHandle<()>,
}

/// Serves `app` on `port` (0: a free one).
pub async fn serve(port: u16, app: Router) -> std::io::Result<Served> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
    let addr = listener.local_addr()?;
    let task = tokio::spawn(async move {
        axum::serve(listener, app).await.expect("the app serves");
    });
    Ok(Served { addr, task })
}

impl Served {
    /// Its address: `http://127.0.0.1:PORT`.
    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// A request as it came.
#[derive(Clone, Debug)]
pub struct Asked {
    pub method: Method,
    /// with its query
    pub path: String,
    pub headers: HeaderMap,
    pub body: Bytes,
    /// its body, when that is JSON: read once, as the tests ask for it again and again
    pub json: Option<Value>,
    pub at: Instant,
}

impl Asked {
    /// The header `name`, when it has one that is text.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name)?.to_str().ok()
    }
}

/// Every request to a stand-in, in order, whatever came of it.
#[derive(Clone, Debug, Default)]
pub struct Record(Arc<Mutex<Vec<Asked>>>);

impl Record {
    /// `app`, whose requests are kept here before it is asked.
    pub fn of(&self, app: Router) -> Router {
        app.layer(middleware::from_fn_with_state(self.clone(), keep))
    }

    /// What `of` makes of each request, where it makes anything.
    pub fn each<T>(&self, of: impl FnMut(&Asked) -> Option<T>) -> Vec<T> {
        self.0.lock().unwrap().iter().filter_map(of).collect()
    }

    /// What `of` makes of each JSON body posted to `path`.
    pub fn posted<T>(&self, path: &str, of: impl Fn(&Asked, &Value) -> T) -> Vec<T> {
        self.each(|asked| {
            let there = asked.method == Method::POST && asked.path == path;
            Some(of(asked, asked.json.as_ref().filter(|_| there)?))
        })
    }

    /// What there was, which is forgotten here.
    pub fn take(&self) -> Self {
        let there = std::mem::take(&mut *self.0.lock().unwrap());
        Self(Arc::new(Mutex::new(there)))
    }
}

async fn keep(State(record): State<Record>, request: Request, next: Next) -> Response {
    let at = Instant::now();
    let (parts, body) = request.into_parts();
    // (one that breaks off in its body never came)
    let Ok(body) = to_bytes(body, usize::MAX).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    record.0.lock().unwrap().push(Asked {
        method: parts.method.clone(),
        path: parts.uri.to_string(),
        headers: parts.headers.clone(),
        body: body.clone(),
        json: serde_json::from_slice(&body).ok(),
        at,
    });
    next.run(Request::from_parts(parts, Body::from(body))).await
}
