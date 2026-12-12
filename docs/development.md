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
```

`pnpm --dir web fmt` formats with oxfmt. Oxlint checks the scripts in `.svelte` files.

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

Browser tests ([Playwright](https://playwright.dev), in `web/e2e/`) drive the built page in a real
browser. Each test starts its own stand-in FLM (`e2e/fake-flm.ts`) and its own `nektar-server`
(`e2e/backend.ts`). Install Chromium once, then run the suite.

```bash
pnpm --dir web exec playwright install chromium
pnpm --dir web e2e
```

A failed test keeps a trace in `web/test-results/`. Replay it with
`pnpm --dir web exec playwright show-trace <trace.zip>`.

App tests (`web/e2e/app/`) drive the desktop app in WebKitGTK through `WebKitWebDriver`. On
Fedora 45, `webkitgtk6.0` provides the driver. Each test opens its own window, with its own
port, data directory, D-Bus session and stand-in FLM. Run the suite in a graphical session.

```bash
pnpm --dir web e2e:app
```

`pnpm --dir web icons` redraws the hummingbird icons, the app's in `src-tauri/icons/` and the
installed page's in `web/public/`, using `web/scripts/app-icon.ts`.
