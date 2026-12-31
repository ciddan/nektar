# llama.cpp beside FastFlowLM

Nektar can also run models through llama.cpp's `llama-server`, on the GPU or the CPU, for GGUF
models FastFlowLM doesn't have. Its models are listed in the same picker as FLM's, under their
own heading, and each chat goes to the runner that has its model. llama.cpp isn't part of Nektar:
install a build of your own (see below).

The desktop app (or `nektar-server --start-llama`) runs `llama-server` itself, as a router, on a
free loopback port, and stops it on exit. Settings → llama.cpp says whether it runs, and sets:

- whether to start it with Nektar;
- the command: `llama-server` on `PATH`, or a full path. The card shows it, and the program
  it runs, but doesn't set it: that is the config file's to do (below).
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

### What only the config file sets

Settings is a web page, and whatever can send its requests (a phone through the proxy, a program
on the machine) can save what it saves. So what could make Nektar run a program, or write
somewhere, isn't Settings' to set. It goes in the config file, `~/.config/nektar/config.toml`,
which takes your account to edit:

```toml
[llama_server]
command = "/opt/llama/llama-server"
extra_args = "-ngl 99 --log-file /tmp/llama.log"
```

- **the command**, `command`;
- **extra arguments that have `llama-server` start programs, or let the model**: its built-in
  tools, agent mode and MCP servers (`--tools`, `--agent`, `--mcp-servers-json`), and the folder
  it runs ffmpeg from (`--video-ffmpeg-dir`);
- **extra arguments that name a file, a folder or an address** for it to write to or open:
  `--log-file`, `--log-prompts-dir`, `--slot-save-path`, `--path`, `--media-path`, and any
  other whose value `llama-server --help` calls a file, a path, a folder or a URL, or whose
  value reads as one.

**Restart llama-server** in the card reads the file again, so a change there needs no restart of
Nektar. In Settings, one of these arguments shows with the others. It can stay as it is while
the options around it change, or be taken away, but not be added or pointed elsewhere: the card
says so, and names the file. The same holds for a model's own extra arguments, which have no
place in the file: give such an argument to the router, for every model.

Everything else is Settings' to set, on any device: the numbers and switches a model runs with
(`-ngl`, `--threads`, `--flash-attn`, `--temp`), and the files that are part of a model's
configuration, which `llama-server` reads and doesn't run: `--lora`, `--lora-scaled`,
`--control-vector`, `--grammar-file`, `--json-schema-file`, `--chat-template-file` and
`--lookup-cache-static`.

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

How much a model reasons is a chat's own level. Once the router has loaded a model, Nektar
asks it for the levels its chat template takes (`/props`' `chat_template_caps`), renders the
template to find its default and whether `enable_thinking` turns its thinking off, and keeps
what it found in `reasoning-caps.json` in the data folder until the model's file changes. A
model whose template has no levels, but thinks on or off, gets Low, Medium and High as thinking
budgets (`reasoning_budget_tokens`): a fifth, a half and four fifths of the room the context
has left, at most 4,096, 16,384 and 32,768 tokens. Whatever the level, a thinking round leaves
room for its answer, and the model is told "Time to answer." when its budget runs out; with
under 1,024 tokens to think in, it answers without thinking.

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
  one of them. A model that loads can still run out of the GPU's memory while it answers, as with
  many pictures at once: the reply then says so, and isn't asked for again, when Nektar runs
  llama-server and so has its log;
- speculative decoding with its draft model, off by default. With Gemma 4's MTP draft, a short
  code reply came at 35 tokens a second here, against 15–18 without; prose gains little. A model
  whose own file holds a multi-token-prediction head, as Qwen 4's does (its header's
  `nextn_predict_layers`), has the switch with no draft model: its preset gets
  `spec-type = draft-mtp` alone. How many tokens it drafts at a time is an extra argument, such
  as `--spec-draft-n-max 3`. A model's head that was changed with the rest of it, as an
  abliterated model's may be, drafts little that is kept: the row's stats say how much;
- extra arguments: any other `llama-server` option, such as `--mlock`. Nektar checks them
  against what `llama-server --help` lists, as a preset with an option llama.cpp doesn't know
  stops the router, and refuses those it sets itself.

Sampling (temperature, top-k, top-p, min-p, repetition penalty) is set in Settings → Model, for
the chosen model, rather than here: Nektar sends it with each request, so a change needs no
reload. A sampling option among the extra arguments, such as `--temp 0.6`, still works, as
llama-server's default for the fields a request leaves out.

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
