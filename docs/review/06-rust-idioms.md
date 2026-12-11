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
