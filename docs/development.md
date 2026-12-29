# Development

Debug builds of both binaries serve `web/dist/` from disk, so `pnpm --dir web build` updates
the served files without recompiling Rust. For hot reload in a browser, start the stand-in
FastFlowLM server, Nektar's headless server, and Vite in separate terminals.

```bash
cargo run -p fake-flm --bin fake-flm -- --port 52625
cargo run -p nektar-server
pnpm --dir web dev
```

For hot reload in the desktop app, run `pnpm --dir web app` with FastFlowLM or its stand-in
running. This development command pins the app server to port 8790 by default so Vite on port
5173 can proxy API calls to it. Set `NEKTAR_PORT` to use another port, or set `NEKTAR_SERVER` to
send Vite's API calls to a separate server.

Run the Rust and frontend checks from the repository root.

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets
cargo test --workspace
pnpm --dir web verify
pnpm --dir web test
```

Clippy also holds every crate to the lints in the root `Cargo.toml`'s `[workspace.lints.clippy]`.
CI runs it with `-- -D warnings`, so each warning there is an error. A place that means otherwise
says so with `#[expect(.., reason = "..")]`.

`pnpm --dir web fmt` formats with oxfmt. Oxlint checks the scripts in `.svelte` files.

`pnpm --dir web test` runs the page's unit tests ([Vitest](https://vitest.dev), the
`*.test.ts` files beside what they test in `web/src/`). They are for the page's plain functions,
in Node, without a browser: what markdown and formulas are made into, what is read out of an
imported file or a picture. What needs a page is a browser test, below.

GitHub runs these checks and the browser tests on each push to `main` and each pull request
(`.github/workflows/ci.yml`). It doesn't run the desktop app's tests, which need a graphical
session, or the sandbox's own tests, which need Podman and the built images, the sandbox's and
the fetch image (`cargo test -p nektar-server -- --ignored`). Those install from the stand-in
registry below, never the real ones, and one of them needs `uv` on this machine.

`crates/fake-flm` also has a stand-in `flm` command, `fake-flm-cli` (its `version`, `list`,
`pull` and `remove`, over the catalog `FLM_CONFIG_PATH` names, and a `serve` that runs the
stand-in FLM). The browser and Rust tests use it to exercise the Models section, and starting
`flm serve`, without an NPU.

It also has a stand-in llama.cpp router, `fake-llama-server`, with three models: one that reads
pictures, one that reads text, and one that fails to load. Given `--models-preset`, it lists
that file's models instead, and reads it again on `GET /models?reload=1`, so the tests can have
Nektar start it as it starts `llama-server`. `--help` lists some of llama-server's options, in
its format. The tests use it for the two runners together.

```bash
cargo run -p fake-flm --bin fake-llama-server -- --port 18080
```

And a stand-in Hugging Face, `fake-hf`, serving the repositories in a folder (`DIR/owner/name/`)
as the Hub's API does, at one made-up commit. With `--break-after`, each file's first transfer
stops after that many bytes, as a broken connection does. Point Nektar at it with
`NEKTAR_HF_URL`.

```bash
cargo run -p fake-flm --bin fake-hf -- --root DIR --port 18081
```

And a stand-in OpenAI-compatible API, `fake-openai`, at `http://127.0.0.1:PORT/api/v1` with the
key `sk-fake-key`, as OpenRouter's routes are laid out. It lists a model as OpenAI does, one as
OpenRouter does (with a context and pictures), one that refuses `temperature`, and an embedding
model that can't chat. The first refuses `top_k`, `min_p` and `repetition_penalty`, as OpenAI
does.

```bash
cargo run -p fake-flm --bin fake-openai -- --port 18090
```

And a stand-in RunPod, `fake-runpod`, at `http://127.0.0.1:PORT/v2` with the key `rpa_fake_key` and
the template `fake1template`: a balance, the template, a few GPUs, and pods that cost and run
nothing. AI Toolkit on them takes sets and jobs, and each job goes a tenth of its steps on every
time Nektar looks: every ten seconds, or as often as `NEKTAR_RUNPOD_EVERY_MS` says. Point Nektar
at it with `NEKTAR_RUNPOD_URL`. No test may reach the real one, where a pod costs money.

```bash
cargo run -p fake-flm --bin fake-runpod -- --port 18100
```

And a stand-in git host, `crates/nektar-server/tests/git-server` (Python), serving the bare
repositories in a folder over https on 127.0.0.1 with `git http-backend`, for the sandbox's
clones. It makes a certificate for itself the first time, and prints its port; point Nektar's
`NEKTAR_GIT_CA` at the certificate. It needs `python3`, `openssl` and `git`.

```bash
crates/nektar-server/tests/git-server DIR CERTIFICATES
```

And a stand-in package registry, `crates/nektar-server/tests/registry` (Python), with a few packages
it makes when it starts: npm's at `/npm/`, JSR's at `/jsr/` (and as npm's `@jsr/` scope at
`/jsr-npm/`) and PyPI's at `/pypi/simple`, over https on 127.0.0.1, and prints its port. Its
certificate is made in the folder it is given, signed by a CA of its own there, `ca.pem`. Point
`NEKTAR_NPM_REGISTRY`, `NEKTAR_JSR_URL`, `NEKTAR_JSR_NPM_REGISTRY` and `NEKTAR_PYPI_INDEX` at it,
and `NEKTAR_REGISTRY_CA` at its `ca.pem`. Its `nektar-elsewhere` packages have their files on
another host (`NEKTAR_ELSEWHERE`, a host and port), which the install's proxy refuses. The Rust and
browser tests install from it with the stand-in podman, which runs the fetch script, and its relay
to the server's proxy, with this machine's `npm` and `uv`: the server's tests fail without the one
they use, and the fetch module's own skip and say so. The browser tests give every other backend
registries at port 9, where nothing answers.

```bash
crates/nektar-server/tests/registry .dev-data/registry-certificates
```

Browser tests ([Playwright](https://playwright.dev), in `web/e2e/`) drive the built page in a real
browser. Each test starts its own stand-in FLM (`e2e/fake-flm.ts`) and its own `nektar-server`
(`e2e/backend.ts`). Install Chromium once, then run the suite.

```bash
pnpm --dir web exec playwright install chromium
pnpm --dir web e2e
```

A failed test keeps a trace in `web/test-results/`. Replay it with
`pnpm --dir web exec playwright show-trace <trace.zip>`.

To see the Files page with thousands of files, seed a running debug server's `.dev-data` with
chats full of them: pictures the user attached, documents, files a reply's code wrote, pictures
ComfyUI made and files downloaded, over 120 days. It takes about how many files, and the side of
ComfyUI's pictures in pixels (the user's are half). The browser tests seed a few hundred small
ones with it (`e2e/files-paging.spec.ts`).

```bash
node web/scripts/seed-files.ts http://127.0.0.1:8790 3000 1024
```

To see a chat with hundreds of messages, seed one: questions, a picture with every fifth, and
replies of long Markdown with a table, code, maths, reasoning and steps, a picture made in every
fifth. It takes how many questions (each with its reply) and the chat's id, `long` by default.
The thread draws only the messages near what is on screen (`web/src/lib/thread-window.svelte.ts`);
the browser tests seed a shorter chat with it (`e2e/chat-paging.spec.ts`).

```bash
node web/scripts/seed-chat.ts http://127.0.0.1:8790 300 long
```

App tests (`web/e2e/app/`) drive the desktop app in WebKitGTK through `WebKitWebDriver`. On
Fedora 45, `webkitgtk6.0` provides the driver. Each test opens its own window, with its own
port, data directory, D-Bus session and stand-in FLM. Run the suite in a graphical session.

```bash
pnpm --dir web e2e:app
```

## Coverage

For the page's unit tests, a summary and a report in `web/coverage/`:

```bash
pnpm --dir web test:coverage
```

For the Rust tests, with [cargo-llvm-cov](https://github.com/taiki-e/cargo-llvm-cov), a report in
`target/llvm-cov/html/`. It needs LLVM's tools in the version `rustc -vV` names, which Fedora's
`llvm` package is.

```bash
sudo dnf install llvm
```

```bash
cargo install cargo-llvm-cov
```

```bash
cargo llvm-cov --workspace --html
```

The CI workflow measures both when it is run by hand (Actions, "Run workflow"), and keeps the
reports as an artifact.

`pnpm --dir web icons` redraws the hummingbird icons, the app's in `src-tauri/icons/` and the
installed page's in `web/public/`, using `web/scripts/app-icon.ts`.
