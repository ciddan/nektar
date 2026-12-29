# Running and configuring Nektar

[The README](../README.md#build-and-run) has what to install and how to build. This page covers
what the two binaries start, where they keep things, and their options.

## The desktop app

Launch Nektar. When nothing answers at FLM's address (`127.0.0.1:52625` by default), the app
starts `flm serve` there, and stops it when it quits. An `flm serve` you started yourself is
left alone: it keeps running when Nektar quits.

```bash
cargo run --release -p nektar
```

Settings → flm serve says whether it runs and who started it, and sets what Nektar starts it with:
whether to start it at all, a model to load at start (without one, FLM loads a model on the first
chat), the context length (`--ctx-len`), the power mode (`--pmode`), and any other options. They
are saved in `~/.config/nektar/config.toml` (`$XDG_CONFIG_HOME`, or the file `NEKTAR_CONFIG`
names), in its `[flm_serve]` table. Extra arguments that name a file, a folder or an address, or
that would have `flm` run something, are set in that file and not in Settings, as for llama.cpp
([llama-cpp.md](llama-cpp.md#what-only-the-config-file-sets)); **Restart** in the card reads the
file again. A change applies when Nektar next starts `flm serve`; for one Nektar started, the
section's Restart button applies it now. The output of the `flm serve` Nektar starts goes to
`~/.local/state/nektar/flm-serve.log`.

## The headless server

For browser or API use, start `nektar-server` and open `http://127.0.0.1:8790`. It starts
`flm serve` only with `--start-flm` (llama.cpp's `llama-server` only with `--start-llama`, and
Kokoro, for [speech](speech.md), only with `--start-kokoro`); otherwise, start
`flm serve <model tag>` in its own terminal.

```bash
cargo run --release -p nektar-server
```

Both release binaries embed the page built into `web/dist/`. The desktop app takes a free
loopback port on each launch. Starting it a second time brings the existing window forward.
Set `NEKTAR_PORT` when launching the desktop app if an API client such as Codex needs a fixed
address. The headless server defaults to port 8790.

### The API from another machine

Nektar serves on loopback only, unless `--listen` names another address: `--listen 0.0.0.0`
serves every interface, this machine's loopback included. Another machine then calls it at an
address of this one, which `--allow-host` has to name, as it does a proxy's name:

```bash
nektar-server --listen 0.0.0.0 --allow-host 192.168.1.20
```

From there, other machines reach what any program may use: `/v1/` (chats and the models),
`/health`, `/server`, `/profile`, `/gpu/free` and `/apps`. The page's own routes (the chats,
Settings, the sandbox) still answer only this machine: a request for one from elsewhere is
refused, whatever it sends. So the page itself doesn't work from another machine this way; for
that, see [From a phone, over Tailscale](phone.md).

Each of those callers brings an app's key, `Authorization: Bearer nk_...`: Settings → Apps makes
one per program, and shows it once. So does a call that comes through a reverse proxy here under
an `--allow-host` name, such as Caddy's for a phone. Without one, or with a key no app has, the
answer is 401. Nektar's own page needs none, through a proxy too, and a program on this machine
needs none for any route but `/apps` (see [Routes for other apps](apps.md)). A key goes no
further than Nektar: a runner never sees it, and gets Nektar's own key for FLM when FLM needs
one.

Settings → General → Remote server opens the window on Nektar on another machine instead, and
the app then starts no server or runners of its own; `NEKTAR_SERVER` names one for a launch. See
[The desktop app on another machine's server](remote-server.md).

To install the desktop app, build its packages (see [Packages](packages.md)).

## Telemetry

Either binary can send traces, metrics and logs to stores on your network, once a `[telemetry]`
table in the config file turns it on: see [Telemetry](observability.md). Settings → Server →
Telemetry shows what it was started with.

## Where the data lives

The desktop app and local browsers share chats, prompts, skills, page preferences and each
model's sampling settings through the server. They live in Nektar's data folder, `$XDG_DATA_HOME/nektar` (`~/.local/share/nektar`):
`nektar.db`, with pictures in `attachments/`, and llama.cpp's models, each with its run options,
in `models/`. A picture attached but never sent is deleted a day later. Set `NEKTAR_DATA` to use
another folder with either binary, or pass `--data-dir` to `nektar-server`; llama.cpp's models
go with it unless `NEKTAR_LLAMA_MODELS` or Settings name their own folder. The app starts with
a fresh store when upgrading from a version that kept chats and preferences in browser storage.
A store this version has opened, which it gave a table for skills, is one an older version
refuses to open.

To back up or move the data, stop Nektar first, then copy the data folder. What was written last
may still be in `nektar.db-wal`, beside `nektar.db`, which is SQLite's: when it is there, it goes
with `nektar.db`, which without it misses those writes. A copy made while Nektar runs may not
open, or may be of no one moment.

A debug build, as `cargo run`, `pnpm --dir web tauri dev` and the tests build, keeps its data in
`.dev-data/` in the checkout instead, so developing never reads or changes the installed app's
chats. It shares the installed app's llama.cpp models. `NEKTAR_DATA` and `--data-dir` still
choose another folder.

## FastFlowLM's environment

`flm` needs XRT's libraries, which a terminal gets from XRT's `setup.sh` or the shell's startup
files, but an app started from the desktop menu doesn't. Where they're missing, Nektar does
what `setup.sh` does for the `flm` commands it runs: it sets `XILINX_XRT` to `/opt/xilinx/xrt`
and puts its `lib` folder first in `LD_LIBRARY_PATH`. To use XRT from elsewhere, set
`XILINX_XRT`.

The same goes for `FLM_CONFIG_PATH`, which names the user catalog (`~/.config/flm/model_list.json`,
where `flm-add` keeps added models). Without it, FLM reads only its built-in catalog and doesn't
see the models added to yours. When it isn't set and that file is a catalog, Nektar uses it,
and passes it to the `flm` commands it runs, `flm serve` included. An `flm serve` you start
yourself needs the same `FLM_CONFIG_PATH`, as a shell that sets it has.

## Options

The following flags apply to `nektar-server`. Both binaries read the environment variables
listed here and `NEKTAR_API_KEY` if `flm serve` requires a key.

| Option | Default | What it does |
|---|---|---|
| `--backend URL` (or `--flm`) | `http://127.0.0.1:52625` (`NEKTAR_BACKEND`) | where `flm serve` listens |
| `--llama-url URL` | none (`NEKTAR_LLAMA_URL`) | a llama.cpp `llama-server` started elsewhere, which Nektar uses as it is; see [llama.cpp beside FastFlowLM](llama-cpp.md) |
| `--kokoro-url URL` | none (`NEKTAR_KOKORO_URL`) | a Kokoro server started elsewhere, which Nektar speaks through as it is; see [Speech](speech.md) |
| `--allow-host NAME` | none (`NEKTAR_ALLOW_HOSTS`, comma separated) | a name besides this machine's own that Nektar answers to, a reverse proxy's on this machine (repeatable); see [From a phone, over Tailscale](phone.md) |
| `--remote-url URL` | none (`NEKTAR_REMOTE_URL`) | an OpenAI-compatible API elsewhere, in place of the one Settings names; its key comes from `NEKTAR_REMOTE_KEY`. See [A remote API](remote-api.md) |
| `--model-list PATH` | FLM's built-in catalog, then `$FLM_CONFIG_PATH` | FLM catalogs, to know which models are installed (repeatable) |
| `--models-dir DIR` | `$FLM_MODEL_PATH`, else `~/.config/flm/models` | where FLM keeps model folders (repeatable) |
| `--flm-bin PATH` | `flm` on `PATH`, else in `~/.local/bin` or `~/bin` (`NEKTAR_FLM_BIN`) | the command used to list and download models |
| `--ctx N` | the model's catalog default | the `--ctx-len` flm serve was started with, to show it |
| `--start-flm` | off (on in the desktop app) | start `flm serve` when it isn't running, with the settings in the config file, and stop it on exit |
| `--start-llama` | off (on in the desktop app) | start llama.cpp's `llama-server` with Nektar's models, with the settings in the config file, and stop it on exit |
| `--start-kokoro` | off (on in the desktop app) | start Kokoro with the command and settings in the config file, when there is a command, and stop it on exit; see [Speech](speech.md) |
| `--all-models` | off | list every catalog model, not only installed ones (choosing one makes FLM download it) |
| `--data-dir DIR` | `$XDG_DATA_HOME/nektar` or `~/.local/share/nektar`; `.dev-data` in a debug build (`NEKTAR_DATA`) | the data folder: the database, pictures and llama.cpp's models |
| `--port N` | `8790` (`NEKTAR_PORT`) | the port, or `0` to choose a free port |
| `--listen ADDR` | `127.0.0.1` (`NEKTAR_LISTEN`) | the address to serve on: another lets other machines use the API; see [The API from another machine](#the-api-from-another-machine) |
| `--searx URL` | DuckDuckGo (`NEKTAR_SEARX`) | a SearXNG instance for the chat's web search; strongly recommended, as asking DuckDuckGo directly is a last resort ([Web search](web-search.md)) |
| `--static DIR` | embedded in release builds, `web/dist/` in debug builds | serve the page from a different directory (`NEKTAR_STATIC`) |
