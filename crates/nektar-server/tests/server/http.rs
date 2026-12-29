//! Requests to Nektar and their answers: a client by hand, and the headers a page or an app sends.

use super::*;

// By hand, so a test can send what a browser or an attacker would: any Host, any path.

pub(super) struct Reply {
    pub(super) status: u16,
    headers: Vec<(String, String)>,
    pub(super) body: Vec<u8>,
}

impl Reply {
    pub(super) fn json(&self) -> Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&self.body)))
    }

    pub(super) fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub(super) fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

pub(super) fn request_bytes(
    port: u16,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    headers: &[(&str, &str)],
) -> Vec<u8> {
    let mut head = format!("{method} {path} HTTP/1.1\r\n");
    if !headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("host"))
    {
        head += &format!("Host: 127.0.0.1:{port}\r\n");
    }
    for (name, value) in headers {
        head += &format!("{name}: {value}\r\n");
    }
    if let Some(body) = body {
        if !headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("content-type"))
        {
            head += "Content-Type: application/json\r\n";
        }
        head += &format!("Content-Length: {}\r\n", body.len());
    }
    head += "Connection: close\r\n\r\n";
    let mut bytes = head.into_bytes();
    bytes.extend_from_slice(body.unwrap_or_default());
    bytes
}

pub(super) async fn call(
    nektar: &Nektar,
    method: &str,
    path: &str,
    body: Option<Value>,
    headers: &[(&str, &str)],
) -> Reply {
    let body = body.map(|b| b.to_string().into_bytes());
    call_raw(nektar, method, path, body.as_deref(), headers).await
}

pub(super) async fn call_raw(
    nektar: &Nektar,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    headers: &[(&str, &str)],
) -> Reply {
    call_at(nektar.server.addr, method, path, body, headers).await
}

/// A request to `addr`, which may be another of the server's addresses than the one it gives.
pub(super) async fn call_at(
    addr: SocketAddr,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    headers: &[(&str, &str)],
) -> Reply {
    let stream = sent(addr, method, path, body, headers).await;
    in_time(format!("{method} {path}"), answer_on(stream)).await
}

/// A request to `addr`, sent whole on a connection of its own: its answer is still to be read.
pub(super) async fn sent(
    addr: SocketAddr,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    headers: &[(&str, &str)],
) -> TcpStream {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let request = request_bytes(addr.port(), method, path, body, headers);
    stream.write_all(&request).await.unwrap();
    stream
}

/// The answer that comes on `stream`, to its end.
pub(super) async fn answer_on(mut stream: TcpStream) -> Reply {
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.unwrap();

    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("a complete head");
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .unwrap()
        .split(' ')
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_owned(), value.trim().to_owned()))
        .collect();
    let mut reply = Reply {
        status,
        headers,
        body: raw[split + 4..].to_vec(),
    };
    if reply
        .header("transfer-encoding")
        .is_some_and(|te| te.eq_ignore_ascii_case("chunked"))
    {
        reply.body = dechunk(&reply.body);
    }
    reply
}

fn dechunk(mut raw: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    loop {
        let line_end = raw
            .windows(2)
            .position(|w| w == b"\r\n")
            .expect("a chunk size");
        let size = usize::from_str_radix(std::str::from_utf8(&raw[..line_end]).unwrap().trim(), 16)
            .unwrap();
        if size == 0 {
            return body;
        }
        let start = line_end + 2;
        body.extend_from_slice(&raw[start..start + size]);
        raw = &raw[start + size + 2..];
    }
}

pub(super) fn chat_body(text: &str) -> Value {
    json!({"model": "qwen3:0.6b", "messages": [{"role": "user", "content": text}],
           "temperature": 0.7, "stream": true})
}

pub(super) fn with(mut body: Value, fields: Value) -> Value {
    body.as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    body
}

pub(super) fn sse_events(reply: &Reply) -> Vec<Value> {
    reply
        .text()
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .filter(|data| *data != "[DONE]")
        .map(|data| serde_json::from_str(data).unwrap())
        .collect()
}

/// The client can finish reading a reply before the server has recorded the turn.
pub(super) async fn recorded_turns(nektar: &Nektar) -> Vec<Value> {
    eventually("a turn is recorded", async || {
        let profile = call(nektar, "GET", "/profile", None, &[]).await.json();
        let turns = profile["turns"].as_array().cloned();
        turns.filter(|t| !t.is_empty())
    })
    .await
}

pub(super) const PAGE: [(&str, &str); 1] = [("X-Nektar-UI", "1")];

/// Makes an app in Settings, offers it these skills, and gives its key as an Authorization
/// header's value: `Bearer nk_...`.
pub(super) async fn bearer(nektar: &Nektar, name: &str, skills: &[&str]) -> String {
    let made = call(
        nektar,
        "POST",
        "/store/apps",
        Some(json!({"name": name})),
        &PAGE,
    )
    .await;
    assert_eq!(made.status, 200, "{}", made.text());
    let made = made.json();
    let id = made["app"]["id"].as_str().unwrap().to_owned();
    for skill in skills {
        // what's offered already stays: the page sends the whole list
        let listed = call(nektar, "GET", "/store/apps", None, &PAGE).await.json();
        let mut apps: Vec<Value> = listed
            .as_array()
            .unwrap()
            .iter()
            .filter(|app| app["skills"].as_array().unwrap().contains(&json!(skill)))
            .map(|app| app["id"].clone())
            .collect();
        apps.push(json!(id));
        let path = format!("/store/skills/{skill}/apps");
        let offered = call(nektar, "PUT", &path, Some(json!({"apps": apps})), &PAGE).await;
        assert_eq!(offered.status, 204, "{}", offered.text());
    }
    format!("Bearer {}", made["key"].as_str().unwrap())
}

/// What a browser says of a link on the page that it follows, in place of the page's header.
pub(super) const LINK: [(&str, &str); 1] = [("Sec-Fetch-Site", "same-origin")];

/// What the page sends with a change.
pub(super) const CHANGE: [(&str, &str); 2] =
    [("X-Nektar-UI", "1"), ("Content-Type", "application/json")];
