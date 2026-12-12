# 6. Idiomatic Rust

The crate reads as written by someone fluent: let-chains, `is_some_and`, `take_if`,
`is_none_or`, iterator pipelines instead of index loops, `unsafe` only in a dozen or so small
blocks that call into libc or NVML, and no `clippy` warning at the default level.
The largest idiom question, JSON values as the domain model, has its own file:
[03](03-json-as-the-domain-model.md). The rest is here, most valuable first.

## Large files and long functions

**Gain:** medium. **Effort:** medium, mechanical.

| File | Production lines | What is in it |
|------|------------------|---------------|
| `turns/run.rs` | 1,990 | the turn loop, summaries, titles, the stream reader, and all four tools |
| `store.rs` | 1,506 | schema and migrations, conversations and the message tree, attachments and their cleanup, drafts, prompts, skills, settings |
| `comfy.rs` | 1,343 | the workflow model (pure), LoRA lists (pure), progress and preview parsing, and the HTTP and WebSocket client |
| `hf.rs` | 1,036 | repository listing and quantization grouping (pure), and the resumable download |
| `web.rs` | 978 | search providers, the public-address guard, and HTML-to-text extraction |

Each divides along lines that already exist in the code:

- `turns/run.rs` into `turns/tools/{web,skills,image,code}.rs`, `turns/summary.rs` and
  `turns/title.rs`. The loop stays.
- `comfy.rs` into `comfy/{workflow,lora,progress,client}.rs`. The first three need no network
  and hold most of the tests.
- `store.rs` into `store/{schema,conversations,attachments,drafts,skills}.rs` with
  `impl Store` blocks in each.
- `web.rs`: the guard (`is_public`, `PublicResolver`) is security-critical and deserves a file a
  reviewer can read alone; `PageText` is a self-contained HTML walker.

Clippy's `too_many_lines` (pedantic) names the functions to start with:

| Function | Lines |
|----------|-------|
| `turns::run::run` | 321 |
| `responses::to_chat` | 199 |
| `turns::run::generate_image` | 188 |
| `turns::start` | 186 |
| `Sandbox::run` | 126 |
| `turns::run::web_tool` | 117 |

`run` (`run.rs` line 235) is the one that matters. It keeps about fifteen mutable locals alive
across the whole turn and dispatches tools with an `if / else if` chain over the tool's name
(lines 502 to 528). Three extractions would make it a page:

1. **Building the first request** (lines 290 to 445) into a function that returns a struct:
   the messages, the tools, and what is switched on.
2. **A `Tools` struct** owning `skills`, `loaded`, `what`, `coding`, `comfy`, `images` and
   `searches`, with `async fn call(&mut self, call: &Call, reply: &mut Reply) -> Result<String, Stopped>`
   that matches on the tool name. The round limits live with it.
3. **Finishing** (lines 549 to 581): the finish reason, stats, final save and naming.

`turns::start` (`turns/mod.rs` line 374) similarly validates, begins the turn, reads the store,
and spawns, in one function; the `Begun` enum it already has is the seam.

### What was done

The five files are folders, each file in them one concern with its tests beside it. Nothing a
turn, a download or a search does has changed: the code moved, and what one file needs of
another is `pub(super)`.

| Was | Is now (production lines) |
|-----|---------------------------|
| `turns/run.rs` | `run.rs`, the loop (519); `reply.rs`, the reply being written (124); `answer.rs`, the stream reader (135); `summary.rs` (147); `title.rs` (118); `tools/mod.rs` (311) with `tools/{web,skills,image,code}.rs` (164, 219, 437, 255) |
| `store.rs` | `store/mod.rs`, the store, its errors, saved prompts and settings (188); `schema.rs`, opening and migrating (102); `conversations.rs` (727); `attachments.rs` (210); `drafts.rs` (149); `skills.rs` (232). Each has its types and its own `impl Store` block |
| `comfy.rs` | `comfy/workflow.rs` (684), `lora.rs` (160), `progress.rs` with the websocket (190), `client.rs` (348) |
| `hf.rs` | `hf/files.rs`, the grouping, which asks the network nothing (228); `hub.rs`, the API (171); `pull.rs`, downloads (666) |
| `web.rs` | `web/mod.rs`, search and its providers (734); `guard.rs`, the public-address check and its resolver (124); `page_text.rs` (146) |

The long functions:

- **`run`** is 90 lines: summarize if the context is too full, make the first request, write
  the rounds, finish, name the conversation. `first_request` takes what the request is made of
  (`Asked`) and returns a `Request`; `write_rounds` is the loop; `finish` sets how the reply
  ended and its stats.
- **The tools** are behind a [`Tools`](../../crates/nektar-server/src/turns/tools/mod.rs) struct
  that owns what they share (the skills loaded, the sandbox, ComfyUI's address, the pictures
  made, how many rounds searched). `Tools::call` is a `match` on the tool's name in the order
  the `if / else if` chain had, and `max_rounds`, `definitions` and `system` say what an answer
  with these tools is allowed and told.
- **`turns::start`** is 93 lines, of which the handler's own decisions are the refusals and the
  two kinds of work it spawns. `read_start` reads and checks the request; `Begun::of` says what
  a kind of turn begins with, `Begun::reply_id` which reply it writes and `Begun::save` how it
  is saved; `stored_for` reads what the turn is written with; `sandbox_for` and `summary_cut`
  are the two decisions that were inline.
- **`responses::to_chat`** is 63 lines, with `chat_tools`, `input_messages` and
  `with_one_system_message` beside it.
- **The web tool** is 50 lines, with `open_page`, `search` and `cite`.
- **`generate_image`** is 161 lines (it had 188): keeping the pictures is `keep_pictures`. What
  is left is one `select!` over the job's end, its queue state, the websocket and the user
  stopping, all of which change the same step; splitting it would mean passing nine things to
  the half that follows the job.
- **`Sandbox::run`** is as it was, 126 lines. It is one straight line (the container's
  arguments, the guard that stops it, the timeout, reading the result), and the arguments that
  confine the container read best in one place.

Two things came up on the way. A doc comment in `web.rs` ("An http or https address.") sat on
the wrong function. And `hf::Phase` and `hf::Snapshot` are named only by the list of the page's
types, which is test code, so `hf/mod.rs` re-exports them under `#[cfg(test)]`.

## Errors are strings

**Gain:** medium. **Effort:** medium.

85 function signatures return `Result<_, String>`. For a message that only ever reaches the user,
that is fine and honest. It costs something where a caller has to decide what the failure means:

- HTTP status codes are chosen at each call site from context, not from the error
  (`BAD_GATEWAY` here, `CONFLICT` there for the same kind of failure).
- `store::Error`, `pulls::ModelError`, `supervisor::StartError` and `web::WebError` already show
  the better pattern: an enum per module with the few cases callers distinguish. `store::Error`
  is the model to copy; note that it implements `Display` but not `std::error::Error`, which one
  line fixes.
- `Stopped::Failed(String)` in `run.rs` flattens every upstream failure, so the reply's
  `error` field can't say "the runner is unreachable" differently from "the model refused".

A workable rule: `String` for leaf functions whose message is shown as is; an enum as soon as a
caller matches on, or maps a status from, the failure. `comfy.rs` (15 signatures),
`llama_models.rs` (10) and `runner.rs` (7) are the modules where a `ComfyError`,
`RegistryError` and `RunnerError` would remove the most guessing.

An `impl IntoResponse` on each module's error would also remove most of the 37
`reply(status, json!({"error": ...}))` calls.

### What was done

Looking at every place a string failure meets a status code, the rule above held up, and the
three modules it guessed at did not all need what it proposed. What a caller answers by kind
now has a kind:

- **`RegistryError`** ([`llama_models.rs`](../../crates/nektar-server/src/llama_models.rs)):
  `Invalid` (the request's fault, 400), `Missing` (no model by that id, 404) and `Failed`
  (Nektar couldn't write its own files, 500), with `status()`, `Display`, `std::error::Error`
  and `IntoResponse`. This is where the statuses were guessed: adding a model answered 400
  when its folder couldn't be written, removing one answered 500 whatever went wrong, and new
  run options answered 400 for a write that failed. `add_local`, `install_download`, `remove`,
  `set_options` and `write_presets` return it, and the three routes answer
  `why.into_response()`. The checks beside them (`check_id`, `check_options`, `examine`,
  `browse`) still return a `String`: each only ever says why not, and its callers answer 400.
- **`HubError`** ([`hf/hub.rs`](../../crates/nektar-server/src/hf/hub.rs)): `Invalid`,
  `Missing` (no repository Nektar can read: none, private or gated) and `Failed` (Hugging Face
  unreachable, or an answer that doesn't read). A repository that isn't there was a 502 Bad
  Gateway, as if Hugging Face were down; it is a 404 now, from the lookup and from starting a
  download alike, which converts it with `From<HubError> for ModelError`.
- **`StartError::explain`** ([`supervisor.rs`](../../crates/nektar-server/src/supervisor.rs))
  gives the status and the words for why a server wasn't started. The same three-arm match was
  written out in the flm serve route and the llama.cpp one; each now passes only its own
  sentence for a port something else holds.
- **`store::Error`** implements `std::error::Error`, with the wrapped error as its source.

What stayed a `String`, on purpose:

- **ComfyUI** (`comfy/`, 18 signatures). Every one of its failures ends as the text of a tool
  result the model reads, or of a step the user reads. No caller maps a status from one or
  tells two apart, so by the rule they are leaf messages, and a `ComfyError` would be a wrapper
  around a string.
- **The runner** (`runner.rs`, `upstream.rs`). Every failure there is the runner not doing what
  it was asked, and every caller answers 502 with the message; the message already says whether
  the runner was unreachable or refused. `Stopped::Failed(String)` in a turn is the same: the
  reply's `error` is shown, and nothing reads its kind. If the page ever offers "start
  llama-server" on an unreachable runner, that is the day for a `RunnerError`.
- **Settings** (`serve_settings.rs`, 29 signatures): a function there either says why a value
  can't be saved (its callers answer 400) or why the config file couldn't be written (500),
  never both, so the caller knows which without reading the message.

The 37 `reply(status, json!({"error": ...}))` calls are mostly a route refusing a request in
its own words ("Expected JSON.", "No such turn."), not a module's error passed on, so
`IntoResponse` on the module errors takes away only the handful above. That the server has two
error shapes (`{"error": "..."}` and `{"error": {"message": "..."}}`) is left over from
finding 7, and is the change that would touch the rest.

## Two policies for a poisoned lock

**Gain:** low. **Effort:** small.

102 places call `lock().unwrap()`. `turns/mod.rs` alone uses
`.lock().unwrap_or_else(std::sync::PoisonError::into_inner)`, 6 times, written out each time.
So a panic while holding a lock is survived in the turn's log and fatal everywhere else: after
one panic in, say, `Supervisor::state`, every later request that touches the supervisor panics
too.

Pick one. Either a two-line helper used everywhere:

```rust
fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
```

or `parking_lot::Mutex`, which has no poisoning and a `lock()` that returns the guard directly.
None of the critical sections seen hold a lock across an `.await`, which is the property that
matters, and it is worth keeping: `clippy::await_holding_lock` is on by default and is clean.

### What was done

The server and the desktop shell use `parking_lot`'s `Mutex` and `RwLock`, which don't poison:
a panic while a lock is held releases it, and the next request finds it usable. The crate was
already built, as `scraper` depends on it, so it adds nothing to compile. 125 calls are
`.lock()` (or `.read()` and `.write()`) and no more; the six that spelled out
`unwrap_or_else(PoisonError::into_inner)` in `turns/mod.rs` are the same as every other now,
and the two small functions there that existed to hold that spelling are gone.

It keeps the property that matters and makes it firmer. `parking_lot`'s guards are not `Send`
(the tree turns on only its default features), so holding one across an `.await` in a spawned
task no longer waits for `clippy::await_holding_lock` to notice: it doesn't compile.

`tokio::sync::Mutex`, where a lock is meant to be held across an `.await` (the runner's
`active`, each server's `busy`), is untouched. So are `fake-flm` and the integration tests,
with 73 `lock().unwrap()` between them: there a panic should take the test down with it.

A test, `a_panic_while_holding_a_lock_leaves_it_usable` in `llama_models.rs`, panics a thread
that holds the registry's lock and reads through it afterwards.

## Smaller points

- **A database connection per call.** `Store::connect` (`store.rs` line 442) opens SQLite and sets
  two pragmas for every operation, including the once-a-second save of a reply being written and
  the settings read on every `index.html` request (`page.rs` line 84). SQLite makes this cheap,
  and it keeps `Store` trivially `Clone` and `Send`. If it ever shows in a profile, a single
  connection owned by one blocking thread behind a channel gives the same interface.
- **Quadratic reasoning append.** `Reply::add_reasoning` (`run.rs` line 154) formats the whole
  reasoning text again for each token. Keep it in a `String` field and write it to the body on
  save ([03](03-json-as-the-domain-model.md), step 3).
- **`Reply::content` takes `&mut self`** (`run.rs` line 137) and only reads. Clippy's
  `needless_pass_by_ref_mut` finds it.
- **Doc comments on the wrong item.** The comment describing `/v1/models` sits above
  `listed_models` (`routes.rs` lines 152 to 155) and the `models` handler below has none.
  `profile` has two opening sentences (lines 353 to 355), one stale.
- **`Kind` is serialized by hand.** `Turn::describe` (`turns/mod.rs` line 211) matches each
  variant to the string serde already derives for `Deserialize`. Derive `Serialize` too.
- **Polling where a channel exists.** `Supervisor::wait_ready` (`supervisor.rs` line 213) sleeps
  100 ms in a loop while the struct already has a `watch` channel for exit. A second `watch` for
  readiness removes the loop.
- **Query strings parsed by hand.** `routes.rs` (line 535) and `models.rs` (line 35) build a
  `HashMap` from the URI; `store_routes.rs` and `turns/mod.rs` use axum's `Query<T>` with a
  struct. Use the extractor throughout.
- **`as` casts.** Pedantic clippy counts about 60 numeric `as` casts (`u64 as f64`,
  `usize as u64`, `i64 as usize`). Most are harmless. The ones on values that come from outside
  (token counts from a runner's JSON, sizes from Hugging Face) are worth `try_from` or
  `saturating` conversions.
- **Lint configuration.** There is no `[lints]` table. Adding one to the workspace
  `Cargo.toml` would pin what is already true and keep it true:

  ```toml
  [workspace.lints.clippy]
  await_holding_lock = "deny"
  needless_pass_by_ref_mut = "warn"
  too_many_lines = "warn"
  cast_possible_truncation = "warn"
  ```

  The 207 `doc_markdown` warnings (backticks around identifiers in comments) are not worth
  chasing.
- **`rand` for the session token.** `random_hex` (`lib.rs` line 574) draws from `rand::random`,
  which is a CSPRNG seeded from the OS, so the token is sound. A comment saying that it must
  stay one would protect it from a well-meant switch to a faster generator.
- **`eprintln!` as the log.** 39 call sites write `nektar: ...` to stderr. For a desktop app and
  a systemd user service that is adequate, and it avoids a dependency. If levels or timestamps
  are ever wanted, `tracing` slots in at those call sites.

### What was done

Each point above, in its order.

- **A database connection per call** stays as it is, now with a number behind it. In a release
  build on the review's machine, opening the connection and setting its two pragmas takes 8 µs;
  a settings read through a new connection takes 71 µs against 2 µs on one already open, as
  SQLite reads the schema again for each. So the design costs about 70 µs an operation: one a
  second while a reply is written, one for each page load. A shared connection would need every
  one of the 41 call sites checked for a second `connect` while the first is held, to save
  that.
- **Quadratic reasoning append** was settled with finding 5: the reasoning is appended in place.
- **`Reply::content`** takes `&self`.
- **Doc comments.** `models` had its comment by then; `profile` has one opening sentence, the
  current one.
- **`Kind`** was already serialized by serde, since finding 5 gave the page its type.
- **Polling where a channel exists.** A started server's ready, stopping and gone are one
  `Stage` in a `watch` channel (`supervisor.rs`), which the task that follows the server and
  `stop` write and `wait_ready` and `stop` wait on. `wait_ready` is one `wait_for` where it
  was a loop that locked and slept 100 ms, and returns the moment the server answers. The two
  flags and the second channel that said the same things are gone. A test,
  `the_wait_for_a_server_ends_when_it_is_stopped_or_goes`, waits 30 s for a server that never
  answers and is let go at once by a stop, by the server ending, and by there being none.
- **Query strings parsed by hand.** `models.rs`, `llama.rs` and the web search's route in
  `routes.rs` take axum's `Query` with a struct of what they read; the two copies of
  `query(&uri)` are gone. The web search's numbers stay text in the struct, so one that is no
  number is still refused in the route's own words. One edge differs: a key given twice
  (`?id=a&id=b`) is now a 400 from axum, where the last one won.
- **`as` casts.** The 25 that could cut a number short are conversions that say what becomes
  of one that doesn't fit: `num::count` for a float from a runner's or FLM's output (never
  below zero, never wrapped), `num::millis` for a time, `try_from` elsewhere. One of them was
  more than style: a runner's `index` for a tool call became the length of the round's list of
  calls, so an index of four billion asked for that many. `call_place` in `turns/run.rs` drops
  a piece numbered past 64, with a test. The casts Clippy counts as losing a sign or precision
  (35 in the server, most of them a token count shown as a float) are as they were.
- **Lint configuration.** The workspace's `Cargo.toml` has the table, and each of the four
  crates takes it: `await_holding_lock` denied, and `needless_pass_by_ref_mut`,
  `cast_possible_truncation` and `too_many_lines` warned, which CI's `-D warnings` makes
  errors. `too_many_lines` found five functions. Four are shorter: `generate_image` (146
  lines after main's background pictures) hands a job it queued to `make_in_reply` and takes
  its step from `ImageStep::asked`; `lib::start`, `removal::targets` and
  `responses::responses` each gave up one part with a name (`start_at_launch`,
  `is_a_folder_of_its_own`, `read_request`). `Sandbox::run` is marked with `#[expect]` and the
  reason given under finding 11. The integration tests allow long functions for the file: a
  test tells one story.
- **`rand` for the session token.** `random_hex` says that its generator must stay one made
  for secrets.
- **`eprintln!` as the log** stays, as the point itself concludes.
