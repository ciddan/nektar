# nektar

A lightweight browser chat front end for models running on
[FastFlowLM](https://github.com/FastFlowLM/FastFlowLM) (`flm serve`) on AMD Ryzen AI NPUs.

A Svelte page (`web/`) and one small server (Python's standard library only), so it stays light
next to a large model that already fills most of the machine's memory.
The server serves the page and passes the API calls through to `flm serve`, so the page and the
API share one origin and FLM needs no CORS settings.

nektar is a fork of the chat UI of [colibri](https://github.com/JustVugg/colibri) (Apache-2.0),
trimmed of colibri's inference engines, model downloader and agent launcher. See
[NOTICE](NOTICE).

> **Status: early work in progress.** Everything kept from colibri's page has been ported to
> the Svelte UI in `web/`, and the server to Rust; the Tauri desktop app (`src-tauri/`) runs, and
> is not packaged yet.

## Run

Build the page once (Node and pnpm), then start the server:

```bash
pnpm --dir web install && pnpm --dir web build   # the page, into nektar/static/
flm serve <model tag>                            # FastFlowLM on 127.0.0.1:52625
python3 -m nektar                                # the page on http://127.0.0.1:8790
```

Options:

| Option | Default | What it does |
|---|---|---|
| `--backend URL` (or `--flm`) | `http://127.0.0.1:52625` (`NEKTAR_BACKEND`) | where `flm serve` listens |
| `--model-list PATH` | FLM's built-in catalog, then `$FLM_CONFIG_PATH` | FLM catalogs, to know which models are installed (repeatable) |
| `--models-dir DIR` | `$FLM_MODEL_PATH`, else `~/.config/flm/models` | where FLM keeps model folders (repeatable) |
| `--flm-bin PATH` | `flm` on `PATH` (`NEKTAR_FLM_BIN`) | the command used to list and download models |
| `--ctx N` | the model's catalog default | the `--ctx-len` flm serve was started with, to show it |
| `--all-models` | off | list every catalog model, not only installed ones (choosing one makes FLM download it) |
| `--port N`, `--host H` | `8790`, `127.0.0.1` | where the page is served |
| `--searx URL` | DuckDuckGo (`NEKTAR_SEARX`) | a SearXNG instance for the chat's web search |
| `--allowed-host NAME` | none (`NEKTAR_ALLOWED_HOSTS`) | another Host name the API paths accept, for a reverse proxy or tunnel |
| `--allow-remote-ui` | off (`NEKTAR_ALLOW_REMOTE_UI=1`) | let other machines use the web search and document reader routes |

## What it does

- **Chat**: streaming, the model's reasoning in its own collapsible block, Markdown, LaTeX
  math, copy and regenerate, conversations kept in the browser and exported as Markdown or
  JSON. HTML code blocks open as a page in a side panel.
- **Pictures**: images attached to a message, for models that read them.
- **Documents**: PDF, Word, OpenDocument, PowerPoint, HTML and text files read into the message,
  in the page itself (`web/src/lib/documents.ts`, with pdf.js). Scanned PDF pages come as
  pictures.
- **Web search**: the model can search and read pages before it answers (`web.py`): SearXNG
  with `--searx`, else DuckDuckGo's HTML results.
- **Monitor and Profiling**: the turn in flight, memory and CPU, and where each turn's time went.
- **Models**: browse and filter the local FastFlowLM catalog, see which models are installed or
  loaded, and select an installed model for chat. Download models with progress and stop a pull
  to retry later. Remove models after reviewing the disk size and any shared or dependent models.
  The catalog, downloads, and removal also work with `flm serve` stopped.
- **Responses API**: `/v1/responses` translated to chat completions (`responses_shim.py`), for
  agents such as Codex that speak only that API.

## How it talks to FastFlowLM

FLM speaks the OpenAI API but lacks a few things the page needs, so the server (`flm.py`) fills
them in:

- `/health` is answered here once `flm serve` answers `/v1/version`, with the context size and
  the `flm` process's memory and CPU (from `/proc`).
- `/profile` lists recent turns with FLM's own timings (load, prompt reading, decoding, tok/s,
  prefix-cache use), taken from the usage chunk FLM sends at the end of each reply.
- `/v1/models` lists only installed models, because choosing another makes FLM download it.
- Chat requests are renamed into FLM's fields (`enable_thinking` to `think`,
  `max_completion_tokens` to `max_tokens`) and always ask for usage. Stopping a reply closes the
  connection to FLM, which stops it.
- `/api/ps` (the loaded model) is passed through; FLM's other `/api/` routes are not reachable.

## Development

The page is built into `nektar/static/`, which the server serves:

```bash
cd web && pnpm install && pnpm build
```

While working on it, run Vite's dev server; it passes the API calls to the Python server on
:8790 (`NEKTAR_SERVER` picks another):

```bash
python3 tests/fake_flm.py --port 52625     # a stand-in flm serve, to work without an NPU
python3 -m nektar                          # the server on :8790
cd web && pnpm dev                         # the page with hot reload on :5173
```

Checks:

```bash
.venv/bin/pytest tests                     # the server (python3 -m venv .venv && .venv/bin/pip install -e '.[dev]')
cd web && pnpm verify                      # oxfmt --check, oxlint, svelte-check (TypeScript strict)
```

`pnpm fmt` formats with oxfmt. oxfmt does not format `.svelte` files yet; oxlint does lint their
scripts.

The server is being rewritten in Rust for the Tauri app (`crates/nektar-server`). It answers
every route the Python server does, takes the same options (less `--host`, `--allowed-host` and
`--allow-remote-ui`: it listens on this machine only), and passes the same browser tests:

```bash
cargo run -p fake-flm -- --port 52625            # a stand-in flm serve, in Rust
cargo run -p nektar-server                       # the Rust server on :8790
cargo test --workspace                           # its tests, against the stand-ins
```

`crates/fake-flm` also has a stand-in `flm` command, `fake-flm-cli` (its `version`, `list`,
`pull` and `remove`, over the catalog `FLM_CONFIG_PATH` names), which both servers run in the
browser tests and the Rust tests.

Browser tests ([Playwright](https://playwright.dev), in `web/e2e/`) drive the built page in a real
browser. Each test starts its own stand-in FLM (`e2e/fake-flm.ts`) and its own server in front of
it (`e2e/backend.ts`, the one file that knows which server it is), so no NPU is needed:

```bash
cd web && pnpm exec playwright install chromium   # once
cd web && pnpm e2e                                # builds the page, then runs the tests in Chromium
cd web && pnpm e2e:rust                           # the same, against the Rust server
```

A failed test keeps a trace in `web/test-results/`; `pnpm exec playwright show-trace <trace.zip>`
replays it. There is a `webkit` project too, for the engine Tauri uses on Linux, but Playwright's
WebKit build expects Ubuntu's libraries and does not start on Fedora yet.

### The desktop app

`src-tauri/` is the app: a [Tauri](https://tauri.app) 2 window around the page. It starts the
Rust server in its own process, on 127.0.0.1:8790, and the window shows the server's page, so
the page and its API stay one origin. It reads the same `NEKTAR_*` variables as `nektar-server`
(`NEKTAR_PORT`, `NEKTAR_BACKEND`, `NEKTAR_FLM_BIN`...). It needs WebKitGTK's development
packages (on Fedora: `webkit2gtk4.1-devel libsoup3-devel javascriptcoregtk4.1-devel
librsvg2-devel`).

```bash
cargo run -p nektar                        # the app, showing the page built into nektar/static/
cd web && pnpm app                         # the app, showing Vite's page with hot reload
```

`pnpm app` starts Vite, which passes the API calls to the app's server on :8790. Only one app
runs for a port: starting it again brings its window forward.

App tests (`web/e2e/app/`) drive the real app window in WebKitGTK, through `WebKitWebDriver`
(Fedora's `webkit2gtk4.1` package has it). Each test starts its own app, with its own port,
folders and stand-in FLM; windows open on the desktop while they run:

```bash
cd web && pnpm e2e:app                     # builds the page and the app, then runs the tests
```

The icons in `src-tauri/icons/` are the hummingbird, drawn by `web/scripts/app-icon.ts`;
`pnpm icons` draws them again.

## Security

While the server listens on this machine only (the default), the API paths answer only a
request whose `Host` names this machine, so a page on another site cannot reach `flm serve`
through a name it re-points here. A request that carries an `Origin` from another site is
refused. The page-only routes (`/web/`, `/flm/`) also check the caller's address, the
page's own request header and its `Origin`, and answer only callers on this machine unless
`--allow-remote-ui` is set.

## License

Apache-2.0, see [LICENSE](LICENSE). Third-party components are listed in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
