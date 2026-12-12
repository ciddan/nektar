# Code review: what is left to do

The actions still open from the December 2026 review, checked against the code at `8be8b9f7`.
Each is meant to be a branch of its own. Where one waits on another, it says so.

The threat model throughout: one user, their own machines, a trusted network.

| # | Action | Area | Size |
|---|--------|------|------|
| [S1](#s1-require-the-pages-header-on-reads) | Require the page's header on reads | Security | Small |
| [S2](#s2-script-src-self-for-the-page) | `script-src 'self'` for the page | Security | Medium |
| [S3](#s3-a-login-for-the-proxy) | A login for the proxy | Security | Small |
| [S4](#s4-a-secret-for-local-callers) | A secret for local callers | Security | Large |
| [S5](#s5-the-config-only-arguments-are-found-by-name) | The config-only arguments are found by name | Security | Medium |
| [S6](#s6-smaller-security-points) | Smaller security points | Security | Small |
| [T1](#t1-type-the-rest-of-a-reply) | Type the rest of a reply | Types | Medium |
| [T2](#t2-type-the-remaining-route-replies) | Type the remaining route replies | Types | Medium |
| [T3](#t3-one-shape-for-an-error) | One shape for an error | Types | Small |
| [T4](#t4-name-the-settings-the-server-reads) | Name the settings the server reads | Types | Small |
| [T5](#t5-split-apits-by-area) | Split `api.ts` by area | Types | Small |
| [X1](#x1-run-ci-for-the-first-time) | Run CI for the first time | Tests | Small |
| [X2](#x2-two-browser-tests-fail-now-and-then) | Two browser tests fail now and then | Tests | Small |
| [X3](#x3-the-turn-loops-limits-and-failures) | The turn loop's limits and failures | Tests | Small |
| [X4](#x4-the-runners-supervision) | The runners' supervision | Tests | Small |
| [X5](#x5-the-real-sandbox-test-in-ci) | The real sandbox test in CI | Tests | Small |
| [X6](#x6-split-testsserverrs) | Split `tests/server.rs` | Tests | Small |
| [X7](#x7-files-without-unit-tests) | Files without unit tests | Tests | Medium |
| [X8](#x8-measure-coverage-and-run-webkit) | Measure coverage, and run WebKit | Tests | Small |
| [R1](#r1-review-the-code-that-came-from-main) | Review the code that came from main | Review | Medium |
| [R2](#r2-smaller-points) | Smaller points | Rust, comments | Small |

Suggested order: X1 first, as every later branch leans on CI. Then S1 and S3, which are cheap
and close the widest openings. T2 before T5. The rest as it suits.

## Security

### S1. Require the page's header on reads

`guards::require_page` lets any `GET` through that comes under the right `Host`, without the
`X-Nektar-UI` header. A plain `<img src="http://127.0.0.1:8790/web/search?q=...">` on any site
passes. The other site can't read the answer, but `GET /web/search`, `/web/page`, `/llama/hf`
and `/flm/models?refresh=1` make the server act: enough of them trip DuckDuckGo's bot check and
switch web search off for five minutes.

- In `require_page` (`crates/nektar-server/src/guards.rs`), ask `has_page_header` of `GET` and
  `HEAD` too.
- The page already sends the header with every request (`web/src/lib/http.ts`), except from the
  two `EventSource`s that follow a download, which can't: `llamaPullEvents` and `pullEvents` in
  `api.ts`, used by `llama-models.svelte.ts` and `model-library.svelte.ts`. Read those streams
  with `fetch`, as `events` in `turns-api.ts` does.
- It changes the documented API: `docs/server-api.md`, and the test that lists the page-only
  routes and checks each refuses others.

### S2. `script-src 'self'` for the page

The page puts model output and fetched web text into the DOM as HTML (`Markdown.svelte`,
`Reasoning.svelte`). `markdown.ts` and `math.js` are what stands between a prompt injection and
script on the page's origin, which has the page's authority. The page's policy (`PAGE_POLICY` in
`page.rs`) forbids framing, plugins and `<base>`, but not inline script.

`index.html` has no inline script, so the page is ready for `script-src 'self'`. The obstacle is
the reply preview: `PreviewPanel.svelte` shows a model-written page through `srcdoc`, and a
`srcdoc` frame inherits its parent's policy, so its inline scripts would stop.

- Load the preview from a document of its own (a static `/preview-frame.html` with its own
  permissive policy, still `sandbox="allow-scripts"`), and hand it the HTML by `postMessage`.
- Then add `script-src 'self'` to `PAGE_POLICY`.
- Try it in Chromium and in the desktop app's WebKitGTK before relying on it.

### S3. A login for the proxy

Behind the proxy (`--allow-host`), every request arrives from loopback, so anyone who can reach
Caddy has the page's authority: every chat, the models folder, which runner Nektar talks to, and
reading a local file as a model or an adapter. `docs/phone.md` says the tailnet is the login.
That holds for a tailnet of one person's devices and not for a shared one.

- Caddy can do it without touching Nektar: `basic_auth`, or `forward_auth` against Tailscale's
  identity. Write it into `docs/phone.md` as the default for a tailnet that isn't one person's.

### S4. A secret for local callers

On loopback, being on the machine and sending the page's header is all it takes: another
account, a container with host networking, a sandboxed desktop app with network access. There is
no secret (the session cookie only stands in for FLM's API key, and any local process can fetch
it from `/`).

Only worth doing if other local users are in scope. A token in a `0600` file that the desktop app
passes to its window, or a Unix socket for the app. It is the only thing that tells local
processes apart, and it costs the most.

### S5. The config-only arguments are found by name

`config_only.rs` keeps Settings from adding an extra argument that starts a program or names a
place to write. It decides by the option's name, by what `llama-server --help` calls its value,
and by whether the value reads as a path or a URL. Two gaps:

- A future `llama-server` option that runs something under a name the rules don't catch would
  pass. It is a deny-list over someone else's program.
- For `flm`, whose options Nektar doesn't read, and for `llama-server` when `--help` can't be
  run, an argument is judged by name and value alone: a relative file name under an unknown
  option passes.

Turning it round would close both: Settings may set the options on a list Nektar keeps (the
numbers and switches a model runs with, and the model's own files), and everything else is the
config file's.

### S6. Smaller security points

- **The session cookie has no `Secure` attribute** (`page.rs`). Add it when the request came
  under an allowed host, which is when the page is served through the proxy over HTTPS.
- **`PR_SET_PDEATHSIG` follows the thread that started the server** (`supervisor.rs`). It is
  right while `start` runs on a tokio worker. A start moved into `spawn_blocking` would have the
  runner killed when that thread is reaped. A debug assertion, or a long-lived thread that does
  the starting, would make it hold by construction.
- **`pasted_files`** (`src-tauri/src/files.rs`) reads the file addresses on the clipboard
  whenever the page asks, not only during a paste. Low risk; tie it to a paste if that is cheap.

## Types the server and the page share

`ts-rs` writes `web/src/lib/server-types.ts` from the Rust types listed in `page_types.rs`, and a
test fails when the file is stale. What isn't a struct in Rust yet is still written by hand in
the page, where a field renamed in Rust is a silent `undefined`.

### T1. Type the rest of a reply

A reply's `sources`, `skills`, `files` and `stats` are still JSON in `Message::body`, written and
read by key. Give each a struct, as its steps have (`turns/steps.rs`), and list them in
`page_types.rs`. Then `Msg` and `Stats` in `convs.svelte.ts` can come from the server's types.

Leave as JSON: a step read back from a saved reply (an older Nektar's may have fewer fields),
and the request a turn sends its model, which is the runner's shape.

### T2. Type the remaining route replies

Still built with `json!`:

- the model listings, `/v1/models` and `/llama/models`. `llama.rs` patches `suggested_id` into a
  value that is already serialized, in two places; the field belongs in the struct.
- `/web/providers`, `/profile`, and the store's routes.
- `/jobs` (`Job::describe` in `turns/jobs.rs`) and `/models/sampling` (`sampling.rs`).
- a download's snapshot, which is a struct when written but travels to the page's stream as a
  `Value`; `pulls::is_active_snapshot` reads its phase by name.

Each one typed takes its hand-written copy out of the page: 20 interfaces in `api.ts`, 3 in
`turns-api.ts`, 3 in `store-api.ts`, and what the page sends to start a turn.

### T3. One shape for an error

`json::error` writes `{"error": {"message": ...}}` (30 uses). `reply(status, json!({"error":
text}))` writes `{"error": "text"}` (44 uses). The page's `errorText` in `http.ts` accepts both.
Keep the OpenAI shape for `/v1`, pick one for everything else, and give it a helper so the
`json!` isn't written out each time.

### T4. Name the settings the server reads

`Store::settings` returns `Map<String, Value>`, and the server reads three keys out of it by
name: `theme` (`page.rs`), `advancedTools` and `autoCompact` (`turns/mod.rs`). A struct with
those three and `#[serde(flatten)] rest: Map<String, Value>` for the keys only the page cares
about would name what the server depends on.

### T5. Split `api.ts` by area

`web/src/lib/api.ts` is 418 lines for six unrelated areas: models, llama.cpp, Hugging Face,
serve settings, the remote API, web search, the sandbox. Split it beside the state module that
uses each part. After T2, which deletes most of its interfaces.

## Tests

### X1. Run CI for the first time

`.github/workflows/ci.yml` has never run, as nothing has been pushed. It runs the format check,
Clippy with warnings as errors, the Rust tests, `pnpm verify`, the unit tests and the Chromium
tests. Every command in it passes locally with `CI=1`. Push, and fix what a clean machine finds.
Its coverage job runs only when started by hand.

### X2. Two browser tests fail now and then

Each failed once in a full Chromium run that came straight after a rebuild, then passed every
time when run alone and in the full runs after:

- `e2e/skills.spec.ts`, "a skill is written in the library and offered to the model": after a
  reload the editor's Instructions field was empty, so the reload came before the save landed.
- `e2e/llama-serve.spec.ts`, "without its command, the card says so and Models points there".
  Its failure output was not kept.

Find what each waits on too little, before CI makes them a habit of rerunning.

### X3. The turn loop's limits and failures

No test in `tests/server.rs` for:

- a model that keeps calling tools until `Tools::max_rounds`;
- the search past the limit in one answer ("Search limit reached", `turns/tools/mod.rs`);
- a call to a tool that doesn't exist;
- a turn whose task panics (`watch_turn` and `failed` in `turns/mod.rs`).

The stand-in FLM can be scripted to return tool calls, so each is a short test.

### X4. The runners' supervision

`llama_serve.rs` and `flm_serve.rs` have one unit test each and `pulls.rs` two; the integration
tests carry them through the stand-ins. `supervisor.rs` has the harness for more. Worth a test
each: a runner that never answers on its port and runs into the start timeout, and a restart
while a start is in flight.

### X5. The real sandbox test in CI

The default suite checks the arguments passed to a fake Podman. The one test that proves the
network is off and the filesystem read-only,
`real_sandbox_runs_code_shut_off_from_the_network_and_the_machine`, is ignored unless asked for
(`cargo test -p nektar-server -- --ignored`). Run it in CI if the image can be built there. It
takes 11 seconds.

### X6. Split `tests/server.rs`

It is 7,703 lines, the largest file in the repository. Keep one binary for link time, and split
the source into modules under `tests/server/` (`store.rs`, `turns.rs`, `llama.rs`, `guards.rs`,
and so on) with the shared harness in `mod.rs`.

### X7. Files without unit tests

- `web/src/lib/documents.ts`: the text taken from a PDF or a Word file and sent to the model. It
  needs pdf.js, which wants a browser, so it has only `attachments.spec.ts`.
- `web/src/lib/math.js`: plain JavaScript, minified in style, on the path from model output to
  `{@html}`. `markdown.test.ts` feeds it hostile formulas; the commands those don't reach are
  untested.
- `src-tauri/src/exports.rs`: saving a download through a dialog. It depends on the desktop-app
  suite, which needs a graphical session.
- `crates/nektar-server/src/turns/jobs.rs`: no unit tests; the integration tests carry it.

### X8. Measure coverage, and run WebKit

Line coverage of the Rust code has never been measured: the review's machine has no `llvm-cov`
that reads `rustc`'s profiles. The commands are in `docs/development.md`, and the workflow's
coverage job does the same. The `webkit` Playwright project has not been run either, as WebKit
can't launch on that machine.

## Review

### R1. Review the code that came from main

Merged after the review, and never looked at for complexity, idiom, structure or security:

- pictures made in the background: `turns/jobs.rs`, the background path in
  `turns/tools/image.rs`, and in the page `jobs.svelte.ts`, `PictureNote.svelte` and
  `PictureJobs.svelte`;
- each model's sampling settings: `sampling.rs`, `sampling.svelte.ts`, `ModelSampling.svelte`;
- the reply that goes round in circles, stopped in `turns/run.rs` (`stop_a_loop`);
- Markdown with markdown-it: `markdown.ts`, `markdown-math.ts`, `highlight.ts`,
  `highlighting.svelte.ts`. `markdown.test.ts` checks that hostile text stays text in what
  these write; the code itself was not read as the old renderer was.

### R2. Smaller points

- **Comments that name files that are gone.** `store.rs` in `web/src/lib/skills.svelte.ts`
  (twice) and in `crates/nektar-server/src/web/mod.rs`; `turns/run.rs` in `comfy/workflow.rs`.
  The store is `store/`, and the picture tool is `turns/tools/image.rs`.
- **Casts that lose a sign or precision.** 35 in the server, most of them a token count shown as
  a float. The workspace's lint table covers only the casts that cut a number short. Add
  `cast_sign_loss` and `cast_possible_wrap` if they are wanted held too.
