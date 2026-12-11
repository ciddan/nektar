# How the server talks to the runners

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
  `/llama/serve/restart` are the Settings card's, like `/flm/serve`'s. The settings routes
  don't take the command, or an extra argument that could run a program or name a place to
  write: those are the config file's ([llama-cpp.md](llama-cpp.md#what-only-the-config-file-sets)),
  and a restart reads it again.
- `/remote` and `/remote/settings` are the Remote API card's, for the page only: the settings,
  whether there is a key (never the key), and whether the API answers.
