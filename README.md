# nektar

A lightweight desktop chat app for models running on
[FastFlowLM](https://github.com/FastFlowLM/FastFlowLM) (`flm serve`) on AMD Ryzen AI NPUs.

The Tauri app runs the Rust server in-process and shows the Svelte page in a WebKitGTK window.
The same server runs headless for browser or API use. It serves the page and proxies API calls
to `flm serve`, so the page and API share one origin and FLM needs no CORS settings.

nektar is a fork of the chat UI of [colibri](https://github.com/JustVugg/colibri) (Apache-2.0),
trimmed of colibri's inference engines, model downloader and agent launcher. See
[NOTICE](NOTICE).

## Run

Build from source with Rust, Node.js and pnpm. The desktop app needs WebKitGTK's development
packages. On Fedora, install `webkit2gtk4.1-devel`, `libsoup3-devel`,
`javascriptcoregtk4.1-devel` and `librsvg2-devel`.

```bash
pnpm --dir web install
pnpm --dir web build
```

Launch Nektar. When nothing answers at FLM's address (`127.0.0.1:52625` by default), the app
starts `flm serve` there, and stops it when it quits. An `flm serve` you started yourself is
left alone: it keeps running when Nektar quits.

```bash
cargo run --release -p nektar
```

Settings → flm serve says whether it runs and who started it, and sets what Nektar starts it
with: whether to start it at all, a model to load at start (without one, FLM loads a model on the
first chat), the context length (`--ctx-len`), the power mode (`--pmode`), and any other
options. They are saved in `~/.config/nektar/config.toml` (`$XDG_CONFIG_HOME`, or the file
`NEKTAR_CONFIG` names), in its `[flm_serve]` table. A change applies when Nektar next starts
`flm serve`; for one Nektar started, the section's Restart button applies it now. The output of
the `flm serve` Nektar starts goes to `~/.local/state/nektar/flm-serve.log`.

For browser or API use, start `nektar-server` and open `http://127.0.0.1:8790`. It starts
`flm serve` only with `--start-flm` (and llama.cpp's `llama-server` only with `--start-llama`);
otherwise, start `flm serve <model tag>` in its own terminal.

```bash
cargo run --release -p nektar-server
```

Both release binaries embed the page built into `web/dist/`. The desktop app takes a free
loopback port on each launch. Starting it a second time brings the existing window forward.
Set `NEKTAR_PORT` when launching the desktop app if an API client such as Codex needs a fixed
address. The headless server defaults to port 8790.

The desktop app and local browsers share chats, prompts, skills and page preferences through the
server. They live in Nektar's data folder, `$XDG_DATA_HOME/nektar` (`~/.local/share/nektar`):
`nektar.db`, with pictures in `attachments/`, and llama.cpp's models, each with its run options,
in `models/`. A picture attached but never sent is deleted a day later. Set `NEKTAR_DATA` to use
another folder with either binary, or pass `--data-dir` to `nektar-server`; llama.cpp's models
go with it unless `NEKTAR_LLAMA_MODELS` or Settings name their own folder. The app starts with
a fresh store when upgrading from a version that kept chats and preferences in browser storage.
A store this version has opened, which it gave a table for skills, is one an older version
refuses to open.

A debug build, as `cargo run`, `pnpm --dir web tauri dev` and the tests build, keeps its data in
`.dev-data/` in the checkout instead, so developing never reads or changes the installed app's
chats. It shares the installed app's llama.cpp models. `NEKTAR_DATA` and `--data-dir` still
choose another folder.

To install the desktop app, build its packages (see [Packages](#packages)).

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

The following flags apply to `nektar-server`. Both binaries read the environment variables
listed here and `NEKTAR_API_KEY` if `flm serve` requires a key.

| Option | Default | What it does |
|---|---|---|
| `--backend URL` (or `--flm`) | `http://127.0.0.1:52625` (`NEKTAR_BACKEND`) | where `flm serve` listens |
| `--llama-url URL` | none (`NEKTAR_LLAMA_URL`) | a llama.cpp `llama-server` started elsewhere, which Nektar uses as it is; see [llama.cpp beside FastFlowLM](#llamacpp-beside-fastflowlm) |
| `--allow-host NAME` | none (`NEKTAR_ALLOW_HOSTS`, comma separated) | a name besides this machine's own that Nektar answers to, a reverse proxy's on this machine (repeatable); see [From a phone, over Tailscale](#from-a-phone-over-tailscale) |
| `--remote-url URL` | none (`NEKTAR_REMOTE_URL`) | an OpenAI-compatible API elsewhere, in place of the one Settings names; its key comes from `NEKTAR_REMOTE_KEY`. See [A remote API](#a-remote-api) |
| `--model-list PATH` | FLM's built-in catalog, then `$FLM_CONFIG_PATH` | FLM catalogs, to know which models are installed (repeatable) |
| `--models-dir DIR` | `$FLM_MODEL_PATH`, else `~/.config/flm/models` | where FLM keeps model folders (repeatable) |
| `--flm-bin PATH` | `flm` on `PATH`, else in `~/.local/bin` or `~/bin` (`NEKTAR_FLM_BIN`) | the command used to list and download models |
| `--ctx N` | the model's catalog default | the `--ctx-len` flm serve was started with, to show it |
| `--start-flm` | off (on in the desktop app) | start `flm serve` when it isn't running, with the settings in the config file, and stop it on exit |
| `--start-llama` | off (on in the desktop app) | start llama.cpp's `llama-server` with Nektar's models, with the settings in the config file, and stop it on exit |
| `--all-models` | off | list every catalog model, not only installed ones (choosing one makes FLM download it) |
| `--data-dir DIR` | `$XDG_DATA_HOME/nektar` or `~/.local/share/nektar`; `.dev-data` in a debug build (`NEKTAR_DATA`) | the data folder: the database, pictures and llama.cpp's models |
| `--port N` | `8790` (`NEKTAR_PORT`) | the loopback port, or `0` to choose a free port |
| `--searx URL` | DuckDuckGo (`NEKTAR_SEARX`) | a SearXNG instance for the chat's web search |
| `--static DIR` | embedded in release builds, `web/dist/` in debug builds | serve the page from a different directory (`NEKTAR_STATIC`) |

## Packages

The desktop app comes as an RPM and an AppImage. Building them needs what [Run](#run) lists,
with the page's dependencies installed (`pnpm --dir web install`). Tauri's bundler writes the
RPM itself, so `rpm-build` isn't needed. The first build downloads what the bundler adds into
`~/.cache/tauri`, so it needs a network connection: Tauri's GStreamer plugin for the RPM, and
AppImage's tools (AppRun, linuxdeploy and its AppImage plugin). Later builds reuse them.

```bash
pnpm --dir web tauri build
```

This builds the page, then the app in release mode with the page embedded, then both packages:

- `target/release/bundle/rpm/Nektar-0.1.0-1.x86_64.rpm`
- `target/release/bundle/appimage/Nektar_0.1.0_amd64.AppImage`

To build only one, name it:

```bash
pnpm --dir web tauri build --bundles rpm
```

The version comes from `src-tauri/tauri.conf.json` (`version`). The package settings (targets,
icons, description, the files shipped with it) are in the same file, under `bundle`.

Install the RPM with dnf. It puts the app in `/usr/bin/nektar`, a menu entry in
`/usr/share/applications/`, its icons in `/usr/share/icons/hicolor/`, and the license files and
Tauri's GStreamer plugin in `/usr/lib/Nektar/`. It depends only on WebKitGTK (`webkit2gtk4.1`) and GTK 3.

```bash
sudo dnf install ./target/release/bundle/rpm/Nektar-0.1.0-1.x86_64.rpm
```

dnf skips a package whose version is already installed. To install a new build of the same
version, reinstall it:

```bash
sudo dnf reinstall ./target/release/bundle/rpm/Nektar-0.1.0-1.x86_64.rpm
```

The AppImage needs no install. Make it executable and run it.

```bash
chmod +x target/release/bundle/appimage/Nektar_0.1.0_amd64.AppImage
./target/release/bundle/appimage/Nektar_0.1.0_amd64.AppImage
```

FastFlowLM isn't bundled. Neither package includes it; install it separately, and the app finds
the `flm` command on `PATH`, in `~/.local/bin` or `~/bin` (or wherever `NEKTAR_FLM_BIN` names).

## What it does

- **Chat**: streaming, the model's reasoning in its own collapsible block, Markdown, LaTeX
  math, copy and regenerate, conversations kept on this computer, shared by the app and
  browsers, and exported as Markdown or JSON. After the first reply, the model gives the
  conversation a short title, unless it has been renamed. HTML code blocks open as a page in a side panel.
- **Long conversations**: the top bar shows how much of the model's context the conversation
  fills. Before a turn that would fill more than 70% of it, the model summarizes the older
  messages, and is sent the summary in their place; the messages stay on screen, with the cut
  marked. A click on the meter does the same at any time, and a reply that was cut off can go
  on with Continue.
- **Pictures**: images attached to a message, for models that read them.
- **Documents**: PDF, Word, OpenDocument, PowerPoint, HTML and text files read into the message,
  in the page itself (`web/src/lib/documents.ts`, with pdf.js). Scanned PDF pages come as
  pictures.
- **Web search** lets the model search and read pages before it answers. The server uses
  SearXNG with `--searx` and DuckDuckGo's HTML results by default. DuckDuckGo answers searches
  that come too often with a bot check instead of results; then web search is off for five
  minutes, and the reply says so. SearXNG doesn't stop that way.
- **Monitor and Profiling**: the turn in flight, the memory and CPU of the runner in use, the
  GPU, and where each turn's time went, with each turn's runner.
- **Models**: browse and filter the local FastFlowLM catalog, see which models are installed or
  loaded, and select an installed model for chat. Download models with progress and stop a pull
  to retry later. Remove models after reviewing the disk size and any shared or dependent models.
  The catalog, downloads, and removal also work with `flm serve` stopped. llama.cpp's models are
  downloaded from Hugging Face or registered from GGUF files on this computer, each with its
  run options (context, KV cache, GPU or CPU, speculative decoding, other llama-server options).
- **Skills**: instructions for one kind of task each, such as writing image prompts or
  technical documentation, kept in a library beside the system prompts. See [Skills](#skills).
- **Remote API**: models from an OpenAI-compatible API elsewhere, listed beside the ones on
  this computer.
- **Responses API** translates `/v1/responses` to chat completions for agents such as Codex.

## llama.cpp beside FastFlowLM

Nektar can also run models through llama.cpp's `llama-server`, on the GPU or the CPU, for GGUF
models FastFlowLM doesn't have. Its models are listed in the same picker as FLM's, under their
own heading, and each chat goes to the runner that has its model. llama.cpp isn't part of Nektar:
install a build of your own (see below).

The desktop app (or `nektar-server --start-llama`) runs `llama-server` itself, as a router, on a
free loopback port, and stops it on exit. Settings → llama.cpp says whether it runs, and sets:

- whether to start it with Nektar;
- the command: `llama-server` on `PATH`, or a full path. The card shows the program it runs.
  An app started from the desktop has the desktop's `PATH`, without the folders a shell adds,
  so Nektar also looks in `~/.local/bin` and `~/bin`, where a build of your own usually goes;
- Nektar's models folder (below);
- how long a model may go unused before llama.cpp frees its memory (`--sleep-idle-seconds`);
  the next chat loads it again;
- any other options, such as `--flash-attn on`. Those Nektar sets itself are refused: `--port`,
  `--host`, `--models-*`, `-m` and the idle time.

They are saved in the config file's `[llama_server]` table. A change starts the router again,
once no reply is in flight. Without the command, the card says so, and the rest of Nektar works
as before. The router's output goes to `~/.local/state/nektar/llama-server.log`.

Add llama.cpp's models in Nektar: Models, then llama.cpp, then **Add a model**. There are two
ways in:

- **Hugging Face.** Give a repository, `unsloth/gemma-4-26B-A4B-it-GGUF` or its address, and
  Nektar lists its GGUF files at the repository's current commit: each quantization (a model in
  parts counts as one), the projectors (`mmproj` files, which let a model read pictures) and the
  drafts (`mtp` or `draft` in the name); a quantization of the same name in two folders shows
  its folder, and LoRA adapters are left out. It picks the largest quantization that leaves
  2 GB of what the GPU can map, and a 16-bit projector; the dialog shows the total against that
  memory and the disk's free space. On a card with memory of its own, such as an NVIDIA card,
  that memory is the card's and the machine's together, as llama.cpp can keep what doesn't fit
  on the card in system memory; the dialog says so when the card alone won't hold the model. Nektar downloads the files into the models folder, from that
  commit, one download at a time (FastFlowLM's included). A broken connection is picked up from
  where it stopped, each file's SHA-256 is checked against Hugging Face's, and the model is
  added when all are in. **Stop** keeps the files so far, and downloading the same model again
  goes on from them. A gated or private repository needs `HF_TOKEN` in Nektar's environment.
- **On this computer.** Pick a GGUF model in a folder, and optionally its projector and a draft
  model. Nektar registers the files where they are, without copying them.

Nektar reads what it shows about each model (size, quantization, trained context, experts,
whether it can think) from the file's header. Each model gets a folder in Nektar's models
folder, `models` in the data folder (the card's setting, else `NEKTAR_LLAMA_MODELS`, names
another), holding a `model.json`, and a downloaded model's files. Removing a downloaded model
deletes its folder; removing one from elsewhere forgets it and leaves its files.

From those, Nektar writes the router's presets to `~/.local/state/nektar/llama-models.ini`, with
each model's files and run options, and starts the router with them:

```bash
llama-server --models-preset ~/.local/state/nektar/llama-models.ini --models-max 1 --no-models-autoload --host 127.0.0.1 --port <free port>
```

Each model has **Run options** under its row:

- its context: 16,384 tokens when added (or its trained context, when smaller), up to the
  trained one;
- its KV cache: 16-bit, or 8-bit or 4-bit, which take a half or a quarter of the memory
  (`cache-type-k`, `cache-type-v`; llama.cpp turns flash attention on for them);
- the GPU, or only the CPU (`device = none`), for a model the GPU can't map. The row warns when
  a model's files are more than the GPU can map. On a card with memory of its own, it says to
  keep part of the model in system memory instead, with `--cpu-moe` (a mixture-of-experts
  model's experts) or `--n-cpu-moe N` (those of N layers) in its extra arguments, until it has
  one of them;
- speculative decoding with its draft model, off by default. With Gemma 4's MTP draft, a short
  code reply came at 35 tokens a second here, against 15–18 without; prose gains little;
- extra arguments: any other `llama-server` option, such as `--temp 0.6`. Nektar checks them
  against what `llama-server --help` lists, as a preset with an option llama.cpp doesn't know
  stops the router, and refuses those it sets itself.

They are kept in the model's `model.json`. After a model is added or removed, or its options
change, Nektar has the router read its presets again (`GET /models?reload=1`, in llama.cpp
b9023 and later), without starting it again. A loaded model whose options changed is unloaded,
so a change waits for its replies to finish. Nektar loads a model when a chat asks for it, and its load time shows in the
Monitor's Profiling. The Monitor names the runner of the model in use and samples its processes
(`llama-server` rather than `flm`). A model llama.cpp runs on the GPU sits in memory the GPU
maps, which the process's RAM leaves out: the Monitor's GPU tile shows it, from the amdgpu
driver, or from NVIDIA's NVML library (`libnvidia-ml.so.1`, which comes with NVIDIA's driver)
when there is an NVIDIA card. That card is then the GPU Nektar reports, even beside the
processor's own graphics drawing the screen. With a draft model, it also shows how many drafted
tokens were kept.

If Nektar is killed or crashes, the `flm serve` and `llama-server` it started are told to stop
too, so no model stays in memory without it.

A router started elsewhere works too: give its address with `--llama-url`, `NEKTAR_LLAMA_URL` or
`url` in `[llama_server]`, and Nektar uses it as it is and leaves it running. Start it with
Nektar's presets (start Nektar first, which writes them), and Nektar has it read them again
after a change. Started with others, it has to be restarted with Nektar's to run Nektar's
models; the Models view says when a model is waiting for that. A router started with
presets of your own lists its models under "From llama-server's own presets"; they can be used
but not removed from Nektar.

The NPU and the GPU share the machine's memory, so Nektar keeps one model in memory across
both runners. Before a request for one of llama.cpp's models, it restarts the `flm serve` it
started without a model, which leaves FLM holding only a small stand-in. Before a request for
one of FLM's, it unloads llama.cpp's model. An `flm serve` you started yourself keeps its model,
so with a large one in memory there may not be room for llama.cpp's.

On an AMD laptop, a Vulkan build of llama.cpp worked better than ROCm. Build one from source with
`cmake -B build -DGGML_VULKAN=ON && cmake --build build --target llama-server`, which needs
`vulkan-headers`, `vulkan-loader-devel` and `glslc`. By default the Radeon iGPU can map only half
the RAM, too little for a model of 16 GB or more. The kernel parameter `ttm.pages_limit` raises
that, in 4 KiB pages: `sudo grubby --update-kernel=ALL --args="ttm.pages_limit=6291456
ttm.page_pool_size=6291456"` allows 24 GiB, after a reboot.

## Skills

A system prompt applies to a whole chat; a skill applies when a message calls for it. Each skill
has a name, a description of when to use it, and instructions. Every request tells the model
each skill's name and description, about a line each, and gives it a `use_skill` tool. When a
message fits a skill, the model calls the tool with its name and gets the instructions back,
then answers following them. A dozen long skills cost little until one is used.

The reply says which skill it used, and whether the model or you chose it. To choose one
yourself, which suits a small model that chooses poorly, pick it under "Skill for this message"
in the message box's **+** menu; it applies to that message.

A loaded skill stays with the conversation: later turns are sent the call that loaded it and
its instructions, as they were then, before the reply that followed them. When the older
messages are summarized, the skills loaded in them go into the system prompt after the
summary. The model needs to handle tool calls, as it does for web search.

## A remote API

Nektar can also chat with the models of an OpenAI-compatible API elsewhere, such as OpenAI,
OpenRouter, or a vLLM, Ollama or LM Studio server on another machine. Set it up in Settings
under Remote API: its address as its documentation gives it (`https://api.openai.com/v1`,
`https://openrouter.ai/api/v1`, `http://gpu-box:8000/v1`) and its key. Its models are listed
beside the ones here, under its own heading, and a chat with one of them goes there. With
`flm serve` and `llama-server` both stopped, they are the only ones, so the server works
without either.

The settings are kept in `[remote_api]` in the config file, and the key in `remote-api-key`
beside it, which only its owner can read. The page never sees the key; the server adds it to
the requests it sends there, which carry nothing else of the page's, neither its cookie nor
Nektar's own key. `--remote-url` (or `NEKTAR_REMOTE_URL`) and `NEKTAR_REMOTE_KEY` take the
place of the saved address and key, for the server run on its own.

```toml
[remote_api]
url = "https://openrouter.ai/api/v1"
name = "OpenRouter"                # its models' heading; absent: its host
models = ["openai/gpt-4.1"]        # the ones to offer; absent: all it lists that can chat
context = 131072                   # the context of a model its list doesn't give one for
pictures = true                    # whether such a model reads pictures
```

A model list that says nothing of a model's context (OpenAI's) leaves the context meter and
the summarizing of long conversations to `context`, 32,768 when it isn't set; lists that do
(OpenRouter's `context_length`, vLLM's `max_model_len`) are used as they are, and so is
OpenRouter's list of what a model reads. The list is asked for at most every 30 seconds.

A request there goes with OpenAI's field names: no `enable_thinking`, which isn't one of them
(whether its model thinks is the model's), and none of its models' earlier reasoning, which
some refuse. A model that refuses a field it can do without, such as `temperature` for
OpenAI's reasoning models, is asked again without it, and from then on its requests go
without it. Its usage has no timings, so the Monitor times its turns as they stream:
reading the prompt until the first token, writing after it, both over the network.

## From a phone, over Tailscale

`nektar-server` can run on a desktop with a GPU and serve its page to your own devices
elsewhere, a phone included, over [Tailscale](https://tailscale.com). A reverse proxy on that
machine, Caddy, gives it a name of its own with a certificate, `https://nektar.example.dev`, and
listens only on the machine's tailnet address, so only devices on your tailnet reach it. Nektar
itself has no login: the tailnet is what keeps others out.

Nektar answers only to this machine's own names (`127.0.0.1`, `localhost`) unless told another:
`--allow-host nektar.example.dev`. A request under that name is one the proxy forwards, from
this machine; under any other name it is refused, as before.

On a phone, the page installs as an app: in Chrome on Android, the menu's **Add to Home
screen**, then **Install**. It opens in a window of its own, with the hummingbird as its icon.
At a phone's width, the conversation list covers the page while it's open, and Enter makes a
new line: the arrow button sends. The chats are the server's: those on the desktop machine, not
the laptop's.

`deploy/` has what the desktop machine needs, for `nektar.ciddan.dev` and ComfyUI at
`comfy.ciddan.dev`, with the domain's DNS at DigitalOcean. Change the names for yours.

1. **Nektar.** Build the server with the page, and run it as a user service that starts
   llama.cpp with it. Stop a `nektar-server` started by hand first: the service takes port 8790.

   ```bash
   pnpm --dir web install && pnpm --dir web build
   cargo build --release -p nektar-server
   cp deploy/nektar-server.service ~/.config/systemd/user/
   systemctl --user enable --now nektar-server
   loginctl enable-linger
   ```

   The service runs `~/Development/nektar/target/release/nektar-server`; change the path if the
   checkout is elsewhere. It searches the web through SearXNG at `127.0.0.1:8888` (see
   [Web search through SearXNG](#web-search-through-searxng)), and through DuckDuckGo while that
   doesn't answer. `journalctl --user -u nektar-server` shows its output.

2. **DNS.** At DigitalOcean, add an A record for each name, `nektar` and `comfy`, with the
   machine's tailnet address, `tailscale ip -4`. Anyone can look the address up, but only the
   tailnet can reach it. Make an API token with write access to the domain's records, for
   Caddy's certificates.

3. **Caddy.** Let's Encrypt can't reach a tailnet address, so Caddy proves the names through
   DNS records instead, which takes a Caddy built with the DigitalOcean module. Install the
   distribution's package for its service and user, then build the one with the module beside
   it:

   ```bash
   sudo pacman -S caddy go
   go run github.com/caddyserver/xcaddy/cmd/xcaddy@latest build --with github.com/caddy-dns/digitalocean
   sudo install caddy /usr/local/bin/caddy
   ```

   Then put the configuration in place: the Caddyfile, the token and the tailnet address in
   `caddy.env` (from `caddy.env.example`), and the service's drop-in, which runs that Caddy
   after Tailscale.

   ```bash
   sudo cp deploy/Caddyfile /etc/caddy/Caddyfile
   sudo install -m 600 deploy/caddy.env.example /etc/caddy/caddy.env
   sudoedit /etc/caddy/caddy.env
   sudo mkdir -p /etc/systemd/system/caddy.service.d
   sudo cp deploy/caddy.service.d/tailnet.conf /etc/systemd/system/caddy.service.d/
   sudo sh -c 'set -a; . /etc/caddy/caddy.env; /usr/local/bin/caddy validate --config /etc/caddy/Caddyfile'
   sudo systemctl daemon-reload
   sudo systemctl enable --now caddy
   ```

   The first start gets the certificates, which takes a minute: `journalctl -u caddy` shows it.

4. **The phone.** With Tailscale on, open `https://nektar.ciddan.dev`, and install it.

ComfyUI's name works while ComfyUI runs on port 9200; otherwise it answers 502. ComfyUI has no
login either, and Caddy changes nothing about where ComfyUI itself listens: one started with
`--listen` is still open on the LAN.

## Web search through SearXNG

Without a search engine of its own, the chat searches DuckDuckGo's plain results page, which
answers a few searches in a row with a bot check instead of results. [SearXNG](https://docs.searxng.org)
asks several engines at once (Google, Bing, Brave, DuckDuckGo, Wikipedia and more), so one
that refuses doesn't stop the search. It runs beside Nektar, not in it: a Python service of its
own, here in a Podman container. `deploy/searxng/` has its settings and the container's user
service, which listens on `127.0.0.1:8888` only:

```bash
sudo pacman -S podman
mkdir -p ~/.config/searxng ~/.config/containers/systemd
cp deploy/searxng/settings.yml ~/.config/searxng/
sed -i "s/ultrasecretkey/$(openssl rand -hex 32)/" ~/.config/searxng/settings.yml
cp deploy/searxng/searxng.container ~/.config/containers/systemd/
systemctl --user daemon-reload
systemctl --user start searxng
systemctl --user enable --now podman-auto-update.timer
```

The first start downloads SearXNG's image. Starting it at boot comes with the container file,
and `loginctl enable-linger` starts it without a login. `curl -s
'http://127.0.0.1:8888/search?q=test&format=json' | head -c 300` shows results when it works. The
settings turn on the JSON results Nektar reads and turn off the limiter, which is for public
instances. SearXNG refuses to start while the secret is still `ultrasecretkey`.
`podman-auto-update.timer` keeps the image current: SearXNG reads other sites' result pages,
and its updates follow their changes.

Then start Nektar with `--searx http://127.0.0.1:8888` (or `NEKTAR_SEARX`), as
`deploy/nektar-server.service` does. Nektar checks that SearXNG answers before each search, and
uses DuckDuckGo while it doesn't.

Settings → Web search lists SearXNG's engines and DuckDuckGo, each with a switch, and shows what
each answered in the last search: an engine that keeps answering with a CAPTCHA is one to turn
off for a while. The same search again within 10 minutes, as when a reply is written again, gets
the results found the first time, so the engines see each query once.

## Running code in a sandbox

With Settings → Advanced tool calling on, the chat's model can run Python or a shell script, to
read what was attached (a picture's metadata, a spreadsheet, a PDF's tables), calculate, or check
code. Each run is a Podman container of its own, from the image `deploy/sandbox/` describes: no
network, a read-only system, no capabilities, at most 1 GB of memory, 2 CPUs, 256 processes and 30
seconds. It sees the chat's files read-only, and writes to a 50 MB folder in its own memory, which
comes back to Nektar when the code ends; nothing in it reaches the network or this machine's disk.
With the switch on, each picture and document is also kept as it was attached, for the code to read.

It needs Podman (`sudo dnf install podman`, or `sudo pacman -S podman`). Turning the switch on the
first time builds the image: Python and its libraries for data, pictures and documents, with
ffmpeg, ImageMagick, poppler, ripgrep, jq and the usual tools. It downloads about 300 MB (the base
image 43 MB, Debian's packages 192 MB, Python's 61 MB) and takes about 1 GB on disk; it built in a
minute here. Settings shows the build as it goes, and what the image has. To build it by hand
instead:

```bash
podman build -t localhost/nektar-sandbox:1 deploy/sandbox
```

Nektar finds `podman` on PATH, or where `NEKTAR_PODMAN` says.

## ComfyUI on the same GPU

ComfyUI and llama.cpp's models can share one GPU. Give Nektar ComfyUI's address in Settings →
llama.cpp, and choose how they share it:

- **Side by side**, the default. Both keep their models on the card, and neither waits for the
  other. The card has to hold a chat model and an image model's work at once.
- **Hand over**, for a card that can't. They take turns. A workflow waits for the reply being
  written to end, then llama.cpp's model leaves the card. A chat that comes while ComfyUI has
  work waits for it to finish, and says so; then ComfyUI's models leave the card, and the
  chat's loads.

Handing over takes Nektar's extension in ComfyUI, which asks Nektar for the GPU before each
workflow (`POST /gpu/free`). Link it into ComfyUI's `custom_nodes` from the checkout, so a pull
updates it too, and start ComfyUI again:

```bash
ln -s "$PWD/deploy/comfyui/nektar_gpu" ~/ComfyUI/custom_nodes/nektar_gpu
```

It finds Nektar at `http://127.0.0.1:8790`, or at `NEKTAR_URL` in ComfyUI's environment. When
Nektar doesn't answer, the workflow runs at once. Side by side, Nektar answers it at once and
frees nothing, so the extension can stay installed either way.

## How it talks to FastFlowLM

The Rust server adapts FastFlowLM's OpenAI API for the page.

- `/health` is answered here once `flm serve` (or `llama-server`) answers, with the context size
  and the memory and CPU of the runner in use (from `/proc`), how busy the GPU is and the memory
  it holds, and which runners answer. The GPU is an NVIDIA card through NVML when there is one
  (`NEKTAR_NVML` names another library, or none when empty, as in the tests, which use
  `fake-nvml`), else the first under `/sys/class/drm` that says how busy it is (which
  `NEKTAR_DRM_DIR` replaces in the tests).
- `/profile` lists recent turns with the runner's own timings (load, prompt reading, decoding,
  tok/s, prefix-cache use), taken from the usage chunk FLM sends at the end of each reply, or
  from llama.cpp's `timings`, which also count a draft model's accepted tokens.
- `/v1/models` lists only installed models, because choosing another makes FLM download it.
  With `--llama-url`, llama.cpp's models follow, each marked with its `runner`.
- Chat requests are renamed into FLM's fields (`enable_thinking` to `think`,
  `max_completion_tokens` to `max_tokens`), or for llama.cpp `enable_thinking` goes into
  `chat_template_kwargs`, and always ask for usage.
- A streamed chat for a llama.cpp model the router hasn't loaded begins with a
  `{"object": "nektar.load", "state": "loading"}` event and another with `"loaded"` and
  `load_s` once the model is in memory, so the page can show the load. A load that fails then
  arrives as an event with an `error`. Stopping a reply closes the
  connection to FLM, which stops it.
- `/api/ps` (the loaded model) is passed through; FLM's other `/api/` routes are not reachable.
- `/llama/models`, `/llama/files`, `/llama/models/add`, `/llama/models/remove`,
  `/llama/models/options`, `/llama/hf` and `/llama/pull` are the Models view's llama.cpp
  section, for the page only: the registry, a folder's GGUF files, adding and removing a model,
  its run options, a Hugging Face repository's files, and the download from it (started,
  followed as server-sent events, stopped). `/llama/serve`, `/llama/serve/settings` and
  `/llama/serve/restart` are the Settings card's, like `/flm/serve`'s.
- `/remote` and `/remote/settings` are the Remote API card's, for the page only: the settings,
  whether there is a key (never the key), and whether the API answers.

## Development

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
model that can't chat.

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

## Security

The server listens on `127.0.0.1`. API routes require a loopback `Host`, or one `--allow-host`
names, and reject write requests with an `Origin` from another site. The page-only routes
(`/web/`, `/flm/`, `/llama/`, `/remote`) also check the caller's address, the page's request
header and, when present, its exact `Origin`. Behind a reverse proxy, everyone who can reach
the proxy can use Nektar: keep it on a private network, as with Tailscale above.

## License

Apache-2.0, see [LICENSE](LICENSE). Third-party components are listed in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
