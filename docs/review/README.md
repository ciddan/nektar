# Code review, December 2026

A review of the whole project at commit `4ae87876` (branch `background-pictures`, the same commit
as `main`), made in a worktree on branch `claude/code-review`. The uncommitted work in the main
checkout (the unread-conversations migration) is not part of it.

It looks at four things: unnecessary complexity, idiomatic Rust, how the UI code is factored, and
security for an app meant for personal use on a trusted network. It also covers the test suites
and where coverage is thin.

## Verdict

The code is in good shape. Clippy's default lints are clean across the workspace, `cargo fmt` and
`oxfmt` are clean, the TypeScript has no `any` or `@ts-ignore`, every test passes, and the security
design is more careful than most personal projects: the SSRF guard resolves names itself, the
sandbox drops every privilege it can, stored files can't run as pages, and the Tauri window gives
the page two commands and nothing else.

The largest opportunities are structural, and they come from one piece of history: the turn used
to be run by the page and now runs in the server, but the server still talks to itself the way
the page talked to it.

## Findings, most valuable first

| # | Finding | Kind | Gain | Effort | Where |
|---|---------|------|------|--------|-------|
| 1 | The server calls its own HTTP handlers, forging a page request and parsing its own SSE | Complexity | High | Medium | [01](01-server-calls-itself-over-http.md) |
| 2 | Anyone who can send the page's header can make Nektar run any program | Security | High | Small to medium | [02](02-page-authority-and-hardening.md#1-the-pages-authority-is-the-users-shell) |
| 3 | No Content-Security-Policy or framing rule on the page | Security | High | Small | [02](02-page-authority-and-hardening.md#2-no-content-security-policy-and-no-framing-rule) |
| 4 | Page-only checks are written by hand in about 30 handlers, in three strengths | Security, complexity | Medium | Small | [02](02-page-authority-and-hardening.md#3-the-page-only-check-is-written-by-hand-in-each-handler) |
| 5 | `serde_json::Value` is the domain model: messages, events, steps and settings are untyped | Rust idiom | High | Large, can be done in steps | [03](03-json-as-the-domain-model.md) |
| 6 | The context arithmetic exists twice, in TypeScript and in Rust, kept equal by hand | Complexity | Medium | Small | [03](03-json-as-the-domain-model.md#the-same-logic-in-two-languages) |
| 7 | The page's types mirror the server's JSON by hand, and errors come in two shapes | Complexity | Medium | Medium | [03](03-json-as-the-domain-model.md#the-pages-types-are-a-hand-made-copy) |
| 8 | No CI, no coverage tool, and no unit tests for the page's pure logic | Tests | Medium | Small | [04](04-tests-and-coverage.md) |
| 9 | A starting server removes every Nektar sandbox container, another instance's too | Bug | Medium | Small | [02](02-page-authority-and-hardening.md#5-a-starting-server-removes-another-instances-containers) |
| 10 | `Chat.svelte` and `Settings.svelte` hold several components' worth each | UI | Medium | Small | [05](05-ui-factoring.md) |
| 11 | Five files over 1,200 lines mix separable concerns; `run` is 321 lines | Complexity | Medium | Medium | [06](06-rust-idioms.md#large-files-and-long-functions) |
| 12 | Errors are `String` in 85 signatures | Rust idiom | Medium | Medium | [06](06-rust-idioms.md#errors-are-strings) |
| 13 | 102 `lock().unwrap()` beside 6 poison-tolerant locks | Rust idiom | Low | Small | [06](06-rust-idioms.md#two-policies-for-a-poisoned-lock) |
| 14 | Three fetch wrappers, repeated turn-state resets, FLM-only wording | UI | Low | Small | [05](05-ui-factoring.md) |
| 15 | Smaller Rust points: a connection per query, quadratic reasoning append, misplaced docs | Rust idiom | Low | Small | [06](06-rust-idioms.md#smaller-points) |

Suggested order of work: 3 and 4 first (an afternoon, and they close the cheapest holes), then 9,
then 1, which makes 5 much easier to do in steps.

## Since the review

| # | What changed | What is still open |
|---|--------------|--------------------|
| 3 | HTML responses carry `frame-ancestors 'none'; object-src 'none'; base-uri 'none'` and `Referrer-Policy: no-referrer`; every page file carries `nosniff` (`page.rs`). The reply preview still runs its scripts, in Chromium and in the desktop app's WebKitGTK. | `script-src 'self'`, which needs the preview moved off `srcdoc` |
| 4 | The page-only routes sit in one router behind `guards::require_page` (`routes.rs`, `page_only`); the 30 hand-written checks and the handler parameters that served them are gone. The rules are the same as before, by method. A test lists every such route and checks it refuses others. | Requiring the page's header on reads (the fourth security point), which changes the documented API and the two `EventSource` streams |
| 9 | A sandbox container's label carries a hash of the data folder's sandbox path (`nektar-sandbox=<hash>`, `sandbox.rs`), and a starting server removes only those with its own. | Containers an older build left behind carry the bare label and are no longer removed; each ends by itself within its 30-second limit |
| 1 | A turn gets its reply from `chat::ask` as a stream of events, without a request to the server's own route; the forged page headers, the aside header and the in-band system split are gone ([details](01-server-calls-itself-over-http.md#what-was-done)). Turns' replies are now counted as completed, not cancelled. | Typed deltas in place of `Value` in the turn loop, which is finding 5 |
| 5 | A turn's events, its phase, a message's role and a reply's steps are typed (`turns/events.rs`, `turns/steps.rs`), each with a test of its JSON; the page is sent what it was ([details](03-json-as-the-domain-model.md#what-was-done)). A reply's reasoning is appended in place, which settles that part of finding 15. | `sources`, `skills`, `files` and `stats`; the replies of the routes not named under 7 |
| 6 | The server answers the context numbers (`GET /turns/context`), and the page's meter asks for them; the page's copy of the arithmetic and of its constants is gone ([details](03-json-as-the-domain-model.md#what-was-done-about-the-two-copies)). | While a reply is written the meter moves every two seconds, not with every token |
| 7 | The replies of `/health`, `/flm/serve`, `/llama/serve`, `/remote`, `/sandbox` and the downloads are structs (finding 5's step 4), and `ts-rs` writes the page's types from them and from a turn's events and steps into `web/src/lib/server-types.ts`. The file is checked in; a test fails when it is stale ([details](03-json-as-the-domain-model.md#what-was-done-about-the-pages-types)). | 18 interfaces in `api.ts`, and `Msg` and `Stats`, are still by hand; the two error shapes; settings as a free-form map |
| 8 | A CI workflow runs the format, lint and test commands and the Chromium tests on each push and pull request. The page has unit tests (Vitest): 152, of which the markdown and formula ones check as a browser would that hostile text stays text. Coverage has a command for the page, and a job for Rust ([details](04-tests-and-coverage.md#what-was-done)). | The workflow has not run yet: it runs once pushed. Rust line coverage is still unmeasured here. `documents.ts`, and the review's test gaps 3 to 7 |
| 2 | Settings no longer chooses what Nektar runs. The llama-server command, and any extra argument that could start a program or name a place to write (for the router, for a model, and for `flm serve`), are set in `config.toml` only; the routes refuse them, Settings shows the command read-only, and a restart from Settings reads the file again (`config_only.rs`; [details](02-page-authority-and-hardening.md#what-was-done)). The parameters a model runs with, and its own files (LoRA, grammar, chat template), stay Settings' to set, from any device. | A caller with the page's authority can still read a local file as a model or an adapter, move the models folder, point Nektar at another llama-server or remote API, and read every chat: the proxy login and the per-install secret (options 2 and 3) are not done. For `flm`, and for llama-server when its `--help` can't be read, an argument is judged by its name and its value alone |
| 10 | `Chat.svelte` is the thread, with the user's message and the message box as `UserMessage.svelte` and `Composer.svelte`; `send()` is three functions. Settings' Remote API, flm serve, llama.cpp and ComfyUI cards are components, and `Settings.svelte` lists them ([details](05-ui-factoring.md#what-was-done)). Nothing a user sees changed: the browser tests pass as they were, and screenshots of 14 scenes match before and after. | The rest of [05](05-ui-factoring.md) is finding 14: a turn's start written four times, three fetch wrappers, and the small things |
| 11 | The five files are folders of one concern a file: `turns/` (the loop, the reply, the stream reader, summaries, titles, and `tools/`), `store/`, `comfy/`, `hf/` and `web/`, with the web guard in a file of its own. `run` is 90 lines over `first_request`, `write_rounds` and `finish`, and the tools are a `Tools` struct with a `match` on the tool's name. `turns::start`, `responses::to_chat` and the web tool are each under 100 lines ([details](06-rust-idioms.md#what-was-done)). Behaviour is unchanged: every test passes as it was. | `Sandbox::run` (126 lines) is still long, for the reason given there, and says so where the lint would; `generate_image` was split with finding 15 |
| 12 | Where a caller answers by the kind of failure, the failure has a kind: `RegistryError` for the llama.cpp models (400, 404 or 500 by whose fault it is, where each route guessed one status for all), `HubError` for Hugging Face (a repository that isn't there is a 404, no longer a 502), and `StartError::explain` in place of the same match written twice. `store::Error` is a `std::error::Error` ([details](06-rust-idioms.md#what-was-done-1)). | ComfyUI's, the runner's and Settings' failures are still strings, deliberately: each is only ever shown, and its callers all answer alike. The two error shapes, from finding 7 |
| 13 | One policy: the server and the desktop shell lock with `parking_lot`, which doesn't poison, so a panic while a lock is held no longer makes every later request that touches it panic too. Its guards aren't `Send`, so holding one across an `.await` in a task doesn't compile ([details](06-rust-idioms.md#what-was-done-2)). | `fake-flm` and the integration tests keep `lock().unwrap()`, where a panic should fail the test |
| 14 | One `request` in `http.ts` for every call the page makes, with the page's header and the status on its errors ([details](05-ui-factoring.md#what-was-done-3)). A turn's start is `begin()` and its end `finish()`, and its times are a clock in a module of their own ([details](05-ui-factoring.md#what-was-done-2)). The page says "No model runner is answering", one action closes the menus, and no lint warning is left ([details](05-ui-factoring.md#what-was-done-4)). | `api.ts` is not split by area, which waits on finding 7's hand-written interfaces; `math.js` is unchanged |
| 15 | The supervisor tells those who wait for a server that it answers, is being stopped or has gone, where they asked ten times a second. A query is read by axum's `Query` into a struct in the three files that parsed it by hand. A number from outside is converted where it could be cut short (`num.rs`), and a runner's number for a tool call can no longer make a list that long. The workspace has a lint table, which CI holds as errors, and the five functions it found over 100 lines are four shorter ones and one marked. The stale comment, the `&mut self` that only read and the note on the session token's generator are done ([details](06-rust-idioms.md#what-was-done-3)). | A database connection per call stays: it costs about 70 µs an operation, measured. `eprintln!` stays the log. The casts that lose a sign or precision (35 in the server) are not in the lint table |

## What was run

| Check | Result |
|-------|--------|
| `cargo fmt --all --check` | clean |
| `cargo clippy --workspace --all-targets` | no warnings |
| `cargo clippy -p nektar-server -- -W clippy::pedantic -W clippy::nursery` | 501 warnings, 207 of them missing backticks in docs; the ones worth acting on are in [06](06-rust-idioms.md) |
| `cargo test -p nektar-server -p fake-flm` | 184 unit and 129 integration tests pass, 1 ignored |
| `cargo test -p nektar-server -- --ignored real_sandbox` | passes against the machine's Podman and `localhost/nektar-sandbox:1` |
| `cargo test -p nektar` (the desktop shell) | 2 pass |
| `pnpm --dir web verify` | passes; oxlint gives 3 `no-shadow` warnings |
| `pnpm --dir web e2e` (Chromium) | 147 pass in 59 s |

Not run: the `webkit` Playwright project, and `pnpm e2e:app`, which opens desktop windows in a
graphical session. Line coverage could not be measured: see [04](04-tests-and-coverage.md).

## How much was read

Read in full: `lib.rs`, `guards.rs`, `routes.rs`, `page.rs`, `turns/mod.rs`, `turns/context.rs`,
`store_routes.rs`, `store_images.rs`, `models.rs`, `supervisor.rs`, `json.rs`, the three files of
`src-tauri`, and in the page `chat.svelte.ts`, `markdown.ts`, `context.svelte.ts`,
`Markdown.svelte`, `PreviewPanel.svelte` and the script of `Chat.svelte`.

Read in part: `turns/run.rs` (the first 1,000 lines), `store.rs` (the first 530), `chat.rs`,
`responses.rs`, `llama.rs`, `hf.rs`, `sandbox.rs`.

Outlined and searched, not read line by line: `comfy.rs`, `web.rs`, `llama_models.rs`,
`serve_settings.rs`, `runner.rs`, `remote.rs`, `pulls.rs`, `removal.rs`, the `fake-flm` crate,
and the rest of the page's components. Findings about these come from their structure and from
targeted searches, and say so where it matters.
