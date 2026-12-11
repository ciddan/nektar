# 1. The server calls its own HTTP handlers

**Kind:** unnecessary complexity. **Gain:** high. **Effort:** medium.

## What happens today

A turn runs in the server (`turns/run.rs`). To get a reply from a model it does not call a
function that streams a reply. It builds an HTTP request addressed to itself and hands it to the
route's handler:

- [`chat::ask`](../../crates/nektar-server/src/chat.rs) (line 72) makes an axum `Request` for
  `POST /v1/chat/completions`, serializes the body to bytes, and calls `chat(...)`.
- [`chat::page_headers`](../../crates/nektar-server/src/chat.rs) (line 51) forges the headers that
  make the guards take it for the page: `Host: 127.0.0.1:<port>`, `X-Nektar-UI: 1`, and the
  session cookie with the real session token. `own_address` (line 65) forges the peer address.
- `chat` parses the bytes back into JSON, and answers with an SSE body.
- [`stream_round`](../../crates/nektar-server/src/turns/run.rs) (line 872) and `answer_text`
  (line 793) read that body with `SseLines`, parse each `data:` line back into a
  `serde_json::Value`, and pick fields out of it by name. The two functions repeat the same loop.

The same pattern gives the turn its model facts:
[`listed_models` and `health_now`](../../crates/nektar-server/src/routes.rs) (lines 156 and 170)
call the `models` and `health` handlers with forged headers, read the response body to bytes, and
parse it.

Three things ride along in-band because the seam is HTTP:

- `X-Nektar-Aside: 1`, a header that says "count this, but don't record it as a turn".
- `prompt_parts::SYSTEM_SPLIT`, a field the turn adds to the request body for the Monitor, which
  `chat` removes again before the request goes to the runner (`chat.rs` line 133).
- `{"object": "nektar.load", ...}` events, which `chat` injects into the stream and `read_chunk`
  filters back out (`run.rs` line 925).

The page no longer calls `/v1/chat/completions` at all (a search of `web/src` finds no use), so
the picture expansion in `store_images::expand`, the aside header and the load events now have
exactly one caller: the server itself.

## Why it matters

- Every token is serialized to JSON, framed as SSE, split into lines, and parsed back, inside one
  process.
- Failures cross the seam as status codes and JSON bodies, which `error_text` (line 991) then
  has to interpret, in two possible shapes.
- The guards are bypassed by constructing credentials, not by not needing them. That works, but
  it means "is this request from the page?" is answered `true` for a request no page made, and
  anyone reading `guards.rs` has to know that.
- An outside caller of `/v1/chat/completions` can send `SYSTEM_SPLIT` or `X-Nektar-Aside` too.
  Neither is dangerous (they only affect the Monitor's records), but they are internal controls
  on a public route.
- It is the main reason `run.rs` works on `Value` throughout (see
  [03](03-json-as-the-domain-model.md)).

## What to do instead

Split `chat` into a core and an adaptor:

```rust
/// What a reply's stream carries.
enum ChatEvent {
    Waiting,                 // ComfyUI has the GPU
    Loading,
    Loaded { load_s: f64 },
    Delta { content: Option<String>, reasoning: Option<String>, tool_calls: Vec<CallPiece> },
    Finish { reason: String },
    Usage { usage: Value, timings: Option<Value> },
}

/// What a turn asks for that an outside caller can't.
struct Internal { aside: bool, system_split: Option<Value> }

async fn chat_stream(app: &Arc<App>, request: ChatRequest, internal: Option<Internal>)
    -> Result<impl Stream<Item = Result<ChatEvent, ChatError>>, ChatError>;
```

- The `/v1/chat/completions` handler becomes: check the caller, parse, call `chat_stream`, write
  each event as an SSE line. The `nektar.load` events are written there.
- `turns/run.rs` calls `chat_stream` and matches on `ChatEvent`. `stream_round`, `answer_text`,
  `read_chunk` and `error_text` shrink to a `match`.
- `page_headers`, `own_address`, the aside header and the in-band `SYSTEM_SPLIT` field go away.
  The store's pictures are read by the turn directly, without the page check that only exists to
  keep outside callers from reading them.
- `listed_models` and `health_now` become `models_list(app) -> Vec<Value>` and
  `health_report(app) -> Value`, which the handlers wrap in `reply(...)`. That part is an hour's
  work and stands on its own.

The integration tests in `tests/server.rs` drive the HTTP routes, so they keep protecting the
behaviour while the inside changes.
