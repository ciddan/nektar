# 3. JSON values are the domain model

**Kind:** idiomatic Rust, and complexity. **Gain:** high. **Effort:** large, but it divides into
steps that each pay for themselves.

**Status:** the four steps below are done, and the page's types for what they cover are
written from the server's; see [what was done](#what-was-done) and
[what was done about the page's types](#what-was-done-about-the-pages-types). The rest of this
page describes the code as it was reviewed.

## What happens today

The server's own data is mostly `serde_json::Value`, built with `json!` and read back by string
key:

- A [`Message`](../../crates/nektar-server/src/store/conversations.rs) has typed `id`, `parent`,
  `created`, `role` and `content`, and then `body: Map<String, Value>` flattened in. Everything
  else lives there under names the code spells out each time: `reasoning`, `finish`, `error`,
  `stats`, `steps`, `sources`, `skills`, `images`, `files`, `summary`.
- `role` is a `String`, compared to `"user"` and `"assistant"` in 18 places. `finish` is a string
  with the values `running`, `stop`, `incomplete`, `aborted`, `error`, written and compared in 8.
  (The review took `finish` for a closed set. It isn't: a runner's own `finish_reason`, such as
  `length`, is kept as it came.)
- A turn's events are `json!({"type": "content", "text": ...})` and so on
  (`turns/mod.rs`, `turns/run.rs`). A turn's phase is a `&'static str`.
- A reply's steps (web, run, read, image) are JSON objects that `run.rs` edits in place by index
  (`set_step`, `forget`, `failed`, lines 1384 to 1406).
- The chat request sent to a runner is a `Value` that `run` grows by `push_message` (line 858).
- Runner status, health, model listings, pull snapshots and settings replies are all `json!`.

By the numbers: `turns/run.rs` has 109 `json!` calls and 101 string-key lookups; `comfy.rs` 102
and 127; `responses.rs` 89 and 88.

Some of this is right. Requests and replies of FLM, llama.cpp, OpenAI-compatible APIs and ComfyUI
are other people's loosely specified JSON, and passing unknown fields through untouched is the
point of a proxy. `json.rs` says as much. The finding is about Nektar's own shapes: the ones it
defines, stores and sends to its own page.

## Why it matters

- **The compiler can't help.** A misspelt key (`"reasonning"`) compiles and reads as absent. A new
  `finish` value has no `match` to be missing from.
- **The shapes are documented only by use.** To learn what a run step holds you read the code
  that builds it, the code that edits it, `runs_text` that counts it, and `RunStep` in
  `convs.svelte.ts`.
- **Small costs add up.** `Reply::add_reasoning` (`run.rs` line 154) rebuilds the whole reasoning
  string for every token, because the field is a `Value` in a map and can't be appended to in
  place. That is quadratic in the length of the reasoning.
- **It forces the duplication below.**

## Suggested steps

Each is independent and leaves the wire format unchanged, so the page and the stored data don't
notice.

1. **Enums for the closed sets.** `Role`, `Finish`, `Phase`, and `Kind` with
   `#[serde(rename_all = "lowercase")]` in both directions. `Turn::describe`
   (`turns/mod.rs` line 211) then stops matching `Kind` to strings by hand.
2. **A typed event.**
   ```rust
   #[derive(Serialize)]
   #[serde(tag = "type", rename_all = "lowercase")]
   enum TurnEvent<'a> {
       Start { reply: &'a Message },
       Content { text: &'a str },
       Reasoning { text: &'a str },
       Reply { fields: ReplyFields },
       Phase { phase: Phase },
       Title { title: &'a str },
       Summary { message: &'a str, summary: &'a str },
       End(TurnEnd),
   }
   ```
   `Turn::emit` takes it and serializes once. This is the page's contract in one place.
3. **Typed fields on the reply being written.** Keep `Message` as the stored, flattened form, but
   let `Reply` in `run.rs` hold `reasoning: String`, `steps: Vec<Step>`, `sources: Vec<Source>`,
   `skills: Vec<UsedSkill>`, and write them into `body` when it saves. `Step` becomes an enum of
   four structs. The in-place JSON editing helpers go away.
4. **Typed replies for Nektar's own routes** (`/health`, `/flm/serve`, `/llama/serve`, `/sandbox`,
   pull snapshots), as `#[derive(Serialize)]` structs. `llama_models::browse` already does this
   and then patches `suggested_id` into the serialized value (`llama.rs` line 139); the field
   belongs in the struct.

Doing [finding 1](01-server-calls-itself-over-http.md) first removes the largest block of
string-key lookups (`read_chunk`) and makes step 3 straightforward.

## What was done

The four steps, with the page's JSON unchanged:

- **Closed sets.** `store::Role`, `turns::Phase`, and `Kind` written by serde as it is read. Not
  `finish`, which is open (see above).
- **Events.** `turns/events.rs` has `TurnEvent` and `End`, with a test of the JSON of each. An
  event is serialized once, when the turn adds it, not once for each page following.
- **Steps.** `turns/steps.rs` has `WebStep`, `RunStep`, `ReadStep` and `ImageStep`, with a test
  of the JSON each is kept as. `set_step`, `forget` and the by-key edits in `run.rs` are gone.
  A reply's reasoning is appended to in place, which was the quadratic copy.
- **Route replies.** `/health` (`routes::Health`), `/flm/serve` and `/llama/serve` (a `Status`
  in `flm_serve.rs` and in `llama_serve.rs`, sharing `supervisor::ServeState`), `/remote`
  (`remote::Status`), `/sandbox`, and a download's snapshot in `pulls.rs` and `hf.rs`. The
  server's own readers use the fields: a turn takes the context size from `Health`, and
  `llama.rs` takes the reason llama-server is off from its status.

What is still JSON, on purpose or for now:

- A step **read back** from a saved reply (`turns/request.rs`, `turns/context.rs`). An older
  Nektar's replies may have fewer fields, so these read what is there.
- The reply's `sources`, `skills`, `files` and `stats`, and the request a turn sends its model.
- The other routes' replies: the model listings (`/v1/models`, `/llama/models`, where
  `suggested_id` is still patched into a serialized value), `/web/providers`, `/profile`, and
  the store's. A download's snapshot is a struct when written, but travels to the page's stream
  as a `Value`, and `is_active_snapshot` reads its phase by name.

One behaviour changed: a message saved with a role that is neither `user` nor `assistant` is
refused as invalid JSON, where the store used to answer "Invalid message role."

## The same logic in two languages

**Gain:** medium. **Effort:** small.

**Status:** done; see [what was done about the two copies](#what-was-done-about-the-two-copies).
The rest of this section describes the code as it was reviewed.

[`context.svelte.ts`](../../web/src/lib/context.svelte.ts) and
[`turns/context.rs`](../../crates/nektar-server/src/turns/context.rs) implement the same
arithmetic: how many tokens a conversation takes, when to compact, and where to cut. The Rust
file's header says it is "ported exactly, so the page's context meter agrees with what the server
compacts at", down to counting UTF-16 code units so the guesses match JavaScript's
`string.length`. The constants `COMPACT_AT`, `KEEP`, `CHARS_PER_TOKEN` and `IMAGE_TOKENS` exist in
both. `msgText` and `message_text`, and the page's run-step slicing (4000, 1500, 1500 characters)
and the server's `runs_text`, are further pairs.

No test compares the two, so they agree for as long as every change is made twice.

The server already has everything the meter needs. Let it answer: add the numbers to
`GET /store/conversations/{id}` (or a small `GET /turns/context?conversation=&model=`), as
`{used, size, cut, can_compact}`. The page keeps only the drawing. About 140 lines of TypeScript
and the parity constraint go away, and `guess_tokens` can count characters however it likes.

If the meter must update while the user types, before anything is saved, keep one small guess in
the page for the draft alone and add it to the server's number.

### What was done about the two copies

`GET /turns/context?conversation=&model=&prompt=` answers `{used, size, can_compact}`
(`context::Use`), counted as a turn in the conversation would count it, with a test of the route.
The page's meter asks it (`followContext` in `context.svelte.ts`) when the conversation, the
model or the system prompt changes and when a turn starts or ends, and every two seconds while a
reply is written, which the server saves every second.

The page's token guessing, its cut and its copies of the constants are gone. `COMPACT_AT`, which
Settings and the monitor show, is written into `server-types.ts` from the Rust constant. What
the page keeps is `sentFrom`, which says where the latest summary is, for marking an edited
message the model is no longer sent.

Three things behave differently:

- While a reply is written the meter moves every two seconds, not with every token.
- Until the server's first answer for a conversation, the meter is not shown.
- `guess_tokens` counts characters, not UTF-16 units, so an emoji counts once and not twice.

The draft being typed is not counted, as before.

## The page's types are a hand-made copy

**Gain:** medium. **Effort:** medium.

[`api.ts`](../../web/src/lib/api.ts) declares about 30 interfaces (`Health`, `LlamaListing`,
`ServeStatus`, `SandboxStatus` and so on) and `convs.svelte.ts` another dozen (`Msg`, `Stats`, the
four step types). Each mirrors a shape the server builds with `json!`. Nothing ties the two
together; a field renamed in Rust is a silent `undefined` in the page until a browser test happens
to look at it.

Once the server's own shapes are structs (step 4 above), generate the TypeScript from them with
`ts-rs` or `specta`, checked in and verified by a test. Until then, the cheap version is a
handful of integration tests that deserialize each route's reply into a struct listing the fields
the page reads.

### What was done about the page's types

`ts-rs` writes [`server-types.ts`](../../web/src/lib/server-types.ts) from the Rust types: 29 of
them, which are a turn's events, kind, phase and end, the four steps, a message's role, and the
route replies typed above with their settings. `page_types.rs` lists them. The file is checked
in, and the test `the_page_s_types_are_those_the_server_sends` fails when it is no longer what
the types give, saying how to write it again
(`NEKTAR_WRITE_TYPES=1 cargo test -p nektar-server page_types`). The page's hand-written copies
of those are gone, so a field renamed in Rust is an error in `pnpm verify`.

To let one definition give both the JSON and the page's type, three shapes changed in Rust and
not in the JSON: a turn's `End` is a struct of what it may end with, a `Step` enum names a
step's `kind`, and a run step's results are optional fields of it.

Still written by hand in the page: 18 interfaces in `api.ts` (the models and their libraries, a
Hugging Face repository's files, `/profile`'s turns, the web providers), `Msg`, `Stats` and the
conversation types in
`convs.svelte.ts`, and what the page sends to start a turn. Each waits for its Rust side to be a
struct. The two things below are open as well.

Two smaller things in the same area:

- **Errors come in two shapes.** `json::error` writes `{"error": {"message": ...}}` (32 uses);
  `reply(status, json!({"error": text}))` writes `{"error": "text"}` (37 uses). The page's
  `errorText` (`api.ts` line 309) accepts both, and so does the server's own `error_text`. Pick
  the OpenAI shape for `/v1` and one shape for everything else, and give the second a helper so
  the `json!` isn't repeated.
- **Settings are a free-form map.** `Store::settings` returns `Map<String, Value>`, and the server
  reads `advancedTools`, `autoCompact` and `theme` out of it by name (`turns/mod.rs` line 468,
  `page.rs` line 85). A struct with `#[serde(flatten)] rest: Map<String, Value>` for the keys only
  the page cares about would name the three the server depends on.
