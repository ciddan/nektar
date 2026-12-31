# Nektar

A chat app for the models you run yourself, on Linux. Nektar chats with models on an AMD Ryzen AI
NPU through [FastFlowLM](https://github.com/FastFlowLM/FastFlowLM), on the GPU or CPU through
[llama.cpp](https://github.com/ggml-org/llama.cpp), and with any OpenAI-compatible API. They
share one model picker, and each chat goes to the runner that has its model.

Nektar starts and stops the runners, downloads their models, and keeps your chats in a database
on your own machine. It is a desktop app, and the same server runs headless for a browser, an
API client, or a phone on your tailnet.

![A chat in Nektar: the conversation list, a question, and a reply with a code block and math](docs/images/chat.png)

<p align="center">
  <img src="docs/images/picker.png" width="460" alt="The model menu, with FastFlowLM's models on the NPU and llama.cpp's under their own headings">
  &nbsp;&nbsp;
  <img src="docs/images/phone.png" width="190" alt="The same chat on a phone">
</p>

## What it does

- **Three places to run a model**: FastFlowLM on the NPU, llama.cpp on the GPU or CPU, and a
  remote API such as OpenRouter or a vLLM server on another machine. The NPU and the GPU share
  the machine's memory, so Nektar keeps one local model loaded and swaps as chats ask.
- **Models**: browse, download and remove FastFlowLM's catalog. Add llama.cpp models from
  Hugging Face or from GGUF files on disk, each with its own run options: context, KV cache,
  GPU or CPU, speculative decoding.
- **Sampling per model**: any model, on any of the three, can have its own temperature, top-k,
  top-p, min-p and repetition penalty, set in Settings and sent with each of its requests.
- **Reasoning levels per chat**: the message box's + menu offers the levels the chosen model
  really has (gpt-oss's Low to High on FastFlowLM, a llama.cpp template's own, OpenAI's
  `reasoning_effort` on a remote API), Off where its thinking turns off, and its default. Each
  chat keeps its own; a new one starts at the last chosen. On llama.cpp a model that only
  thinks on or off gets Low, Medium and High as thinking budgets, and a thinking round always
  leaves room in the context for its answer. A reply's stats say the level it was written at.
- **Chat**: streaming replies with the model's reasoning in its own block, Markdown, LaTeX
  math, and a library of system prompts. HTML code blocks and linked pages open in a side
  panel. Earlier replies go back to the model as they were said, without their reasoning,
  whatever its chat template would keep; within a reply, its reasoning goes back with its tool
  calls.
- **Slots in system prompts**: `{{current_date}}`, `{{current_date_iso}}`, `{{timezone}}`,
  `{{workspace}}`, `{{tools}}`, `{{model}}`, `{{project}}` and `{{chat_title}}` are filled in
  as each reply starts; the prompt editor inserts them and says which names aren't slots. There
  is no slot for the time: it would change the start of every request, and the runner would
  read the whole chat again at each reply.
- **Reply suggestions**: a system prompt can have the model suggest what you could send next,
  after each reply it finishes, shown under the latest reply; one chosen goes in the message
  box. The prompt's own text can steer them, else Nektar's asks for 3 to 5. They are asked for
  as the reply's request goes on, so the runner reads little more; a message waiting in the
  queue, or one sent meanwhile, goes first.
- **Conversations as trees**: edit a question or a reply, ask again and switch between the
  versions, delete one message, or fork a conversation at any message. Export as Markdown or
  JSON, and import the JSON again.
- **Projects**: folders for chats in the conversation list, in the order you drag them into, and
  inside one another up to three levels deep. A chat or a project goes into one by dragging it
  there or from its ⋯ menu, and comes out the same way. Deleting a project deletes the projects
  inside it and puts its chats in the bin.
- **A bin for deleted chats**: Delete in a chat's ⋯ menu puts it in the bin at once, with Undo.
  From the bin, at the foot of the chat list, a chat is restored to its project or deleted for
  good, and the bin is emptied; a chat left there goes for good by itself after 3 days, or the
  days set in Settings → General.
- **Switching chats from the keyboard**: Ctrl+Tab goes back to the chat viewed before, and held
  down lists the chats last viewed, as an editor's tab switcher does. Browsers keep Ctrl+Tab for
  their own tabs, so Ctrl and the key above Tab does the same everywhere. Ctrl+Shift+P or Ctrl+K
  (⌘ on a Mac) opens a box to find a chat by its title or its project. How many chats are kept
  is set in Settings → General (20 by default), and the order survives a reload.
- **Finding text in a chat**: Ctrl+F (⌘F on a Mac), or the search button in the top bar on a
  phone, finds text in the open chat, older messages not shown yet included. Enter goes to the
  next match and Shift+Enter to the one before; the matches on screen are highlighted.
- **A tidier chat list**: Ctrl+B (⌘B on a Mac) shows or hides it, and its Projects and Chats
  sections each fold to their heading, which then counts what they hold.
- **Replies that outlast the page**: the server writes each reply, so it carries on when the
  window closes or the phone sleeps. When the model can't be reached, is busy or breaks off,
  Nektar asks it again, up to three times and a little later each time, and what the broken try
  had written is taken back. When it broke off because llama.cpp ran out of GPU memory, the reply
  says so instead, as asking again would end the same way. A reply whose model goes round in circles, thinking or
  writing the same lines six times in a row, is told so once and goes on without them; the second
  time it is stopped and says so.
- **Going on with a reply**: a reply that was stopped, cut off or failed, or that ran out of tool
  calls or of context, has a Continue button. The model goes on from where it was, with its tools
  and what they gave it so far.
- **Steering a reply**: write while the model works, and Enter has it read the message at its
  next step, between two tool calls, with all it has done so far. Ctrl+Enter (⌘Enter on a Mac)
  sends the message after the reply instead. Each waiting message says which it does and can be
  changed; its Send button has the model leave what it is doing and read it at once.
- **Long conversations**: a meter shows how much of the model's context the conversation fills.
  While an answer is written, it counts all of that answer's work so far.
  Before a turn that would fill more than 70% of it, the model summarizes the older messages
  and is sent the summary in their place; the messages stay on screen. Between the rounds of a
  long tool-calling answer, the context is checked again: the model writes itself a note of its
  work so far to go on from, in place of the work itself (the reply's steps keep it). When that
  isn't enough, older tool results are cleared from what the model is sent, and the earlier
  messages are summarized. The model is told how full the context gets.
  A click on the meter summarizes at any time. Settings turns the automatic compaction off, and
  then an answer that would overflow the context stops cleanly and says so.
- **The message box**: `:` and the start of a shortcode lists emoji to put in its place
  (`:sm` offers 😃 `:smiley:`, 😄 `:smile:`…); `/` and a shortcut chooses a skill or an item of
  the + menu (`/web` turns web search on). Each skill's shortcut is set in the skill library,
  the + menu's in Settings → General.
- **Pictures and documents**: images for models that read them, and PDF, Word, OpenDocument,
  PowerPoint, HTML and text files read into the message.
- **Web search**: the model searches and reads pages before it answers, through SearXNG or
  DuckDuckGo, and the reply lists its sources. Through SearXNG it can search for pictures too,
  shown as a grid in the reply.
- **Code in a sandbox**: the model can run Python, JavaScript, TypeScript or a shell script in a
  Podman container with no network, to read an attachment, calculate, or check code. It can
  clone public repositories and install npm, JSR and PyPI packages, which Nektar fetches for it
  outside the sandbox.
- **Memories**: the model saves what is worth knowing in later chats, and starts each with what
  applies there, everywhere or in a project. A save has Undo, and waits for you once the chat has
  read something from outside. Settings lists them all, to edit and remove.
- **Skills**: instructions for one kind of task each, which the model loads when a message
  calls for one.
- **Monitor and Profiling**: what fills the context, the memory and CPU of the runner in use,
  the GPU, and where each turn's time went.
- **From a phone**: the page installs as an app and reaches a desktop's GPU over Tailscale.
- **ComfyUI on the same GPU**: side by side with the chat model, making pictures in the
  background while the chat goes on, or taking turns on a card that can't hold both.
- **For agents**: an OpenAI-compatible API at the same address, with `/v1/responses` translated
  to chat completions for agents such as Codex.

![The Monitor after a llama.cpp turn: writing speed, time to first token, what fills the context part by part, and the machine's memory and GPU](docs/images/monitor.png)

## Build and run

Nektar is built from source, with Rust, Node.js and pnpm. The desktop app needs WebKitGTK's
development packages. On Fedora, install `webkit2gtk4.1-devel`, `libsoup3-devel`,
`javascriptcoregtk4.1-devel` and `librsvg2-devel`.

```bash
pnpm --dir web install
pnpm --dir web build
cargo run --release -p nektar
```

The runners aren't bundled. Install [FastFlowLM](https://github.com/FastFlowLM/FastFlowLM) for
the NPU, a `llama-server` build for the GPU or CPU, or neither and use a remote API. The app
starts `flm serve` and `llama-server` when they aren't running, and stops the ones it started
when it quits.

For a browser or an API client, run the server on its own and open `http://127.0.0.1:8790`:

```bash
cargo run --release -p nektar-server
```

To install the desktop app, build its RPM or AppImage with `pnpm --dir web tauri build` (see
[Packages](docs/packages.md)). On Windows the same command builds an installer for an app that
opens on [another machine's server](docs/remote-server.md) only: the server itself needs Linux.

## Documentation

| | |
|---|---|
| [Running and configuring](docs/running.md) | what the app and the server start, the data folder, flags and environment variables |
| [Packages](docs/packages.md) | building and installing the RPM and the AppImage, and the Windows installer |
| [llama.cpp](docs/llama-cpp.md) | adding models, run options, sharing memory with FastFlowLM, letting an AMD GPU map more memory |
| [A remote API](docs/remote-api.md) | OpenAI, OpenRouter, or a server on another machine |
| [Skills](docs/skills.md) | how the model chooses and loads them, their files, and pictures with ComfyUI |
| [Documents](docs/documents.md) | what you keep for the model to read: their versions, files, anchors, export, and the changes the model proposes |
| [Memories](docs/memories.md) | what the model keeps between chats: where it applies, when you are asked first, and removing it |
| [Web search](docs/web-search.md) | setting up SearXNG beside Nektar |
| [Running code in a sandbox](docs/sandbox.md) | the Podman container and its limits |
| [From a phone, over Tailscale](docs/phone.md) | the server as a service, behind Caddy, under a name of its own |
| [The desktop app on another machine's server](docs/remote-server.md) | Settings' remote server: a laptop's window on the desktop's chats and models |
| [ComfyUI on the same GPU](docs/comfyui.md) | sharing a card with image generation |
| [Training LoRAs](docs/training.md) | training LoRAs from a chat on a GPU rented from RunPod, once you approve it |
| [Speech](docs/speech.md) | reading text aloud with Kokoro on the CPU: running it, the voices, `/v1/audio/speech` |
| [Telemetry](docs/observability.md) | traces, metrics and logs to stores on your network: what is sent, what never is, and the settings |
| [The server's routes](docs/server-api.md) | how it adapts the runners' APIs for the page |
| [Routes for other apps](docs/apps.md) | the version, and runs of a skill's ComfyUI workflow, for apps such as Loom |
| [Development](docs/development.md) | hot reload, the stand-in runners, and the tests |

## Development

Run the Rust and frontend checks from the repository root.

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets
cargo test --workspace
pnpm --dir web verify
```

A debug build keeps its data in `.dev-data/` in the checkout, apart from the installed app's.
[Development](docs/development.md) has the rest: hot reload, the stand-in runners the tests use
in place of an NPU and a GPU, and the browser and app tests.

## Security

The server listens on `127.0.0.1` and has no login. API routes require a loopback `Host`, or one
`--allow-host` names, and reject write requests with an `Origin` from another site. The
page-only routes (`/web/`, `/sandbox`, `/flm/`, `/models/sampling`, `/remote`, `/llama/`,
`/store/`, `/turns`, `/jobs`, `/queue`; see [the server's API](docs/server-api.md)) also check
the caller's address, the page's request header on every request, a read too, and, when
present, its exact `Origin`. Behind a reverse proxy, everyone
who can reach the proxy can use Nektar: keep it on a private network, as
[with Tailscale](docs/phone.md).

## License and credits

Apache-2.0, see [LICENSE](LICENSE). Third-party components are listed in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

Nektar began as a fork of the chat UI of [colibri](https://github.com/JustVugg/colibri)
(Apache-2.0), and parts of its page carry over from colibri's. [NOTICE](NOTICE) says which.
