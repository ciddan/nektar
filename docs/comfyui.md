# ComfyUI on the same GPU

ComfyUI and llama.cpp's models can share one GPU. Give Nektar ComfyUI's address in Settings →
ComfyUI, and choose how they share it:

- **Side by side**, the default. Both keep their models on the card, and neither waits for the
  other. The card has to hold a chat model and an image model's work at once. Pictures a skill's
  workflow makes come in the background, while the chat goes on (see
  [Skills](skills.md#pictures-made-in-the-background)).
- **Hand over**, for a card that can't. They take turns. A workflow waits for the reply being
  written to end, then llama.cpp's model leaves the card. A chat that comes while ComfyUI has
  work waits for it to finish, and says so; then ComfyUI's models leave the card, and the
  chat's loads.

When Nektar runs llama-server, the chat's prompt cache survives the hand-over. Before the model
leaves the card, llama-server writes the slot holding the chat to `llama-slots/` in Nektar's
data folder; when the model loads again, it reads the slot back, so a long chat goes on without
reading its whole prompt again. The file is read once, and dropped when that model's options
change, when it's removed, or when llama-server starts again. A long chat's cache takes a
gigabyte or more for that while: turn **Keep the prompt cache** off in Settings → ComfyUI to
read the prompt again instead (`keep_cache = false` in `[llama_server]`). A llama-server started
elsewhere keeps no slot.

How long the model takes to load again depends mostly on how much of its file Linux still holds
in memory: ComfyUI's models can push part of it out while a workflow runs, and that part is read
from disk again. Before a model Nektar registered loads, Nektar asks Linux to read what's
missing ahead, all at once, and the log says how it went, as in `loaded qwen4-35b-a3b in 9.8 s,
with 17.4 of 23.0 GB of its files in memory`.

Handing over takes Nektar's extension in ComfyUI, which asks Nektar for the GPU before each
workflow (`POST /gpu/free`). Link it into ComfyUI's `custom_nodes` from the checkout, so a pull
updates it too, and start ComfyUI again:

```bash
ln -s "$PWD/deploy/comfyui/nektar_gpu" ~/ComfyUI/custom_nodes/nektar_gpu
```

It finds Nektar at `http://127.0.0.1:8790`, or at `NEKTAR_URL` in ComfyUI's environment. A
ComfyUI on another machine, or one that reaches Nektar through a name its proxy serves, needs an
app's key (Settings → Apps) as `NEKTAR_KEY`; on Nektar's own machine it needs none. When
Nektar doesn't answer, the workflow runs at once. Side by side, Nektar answers it at once and
frees nothing, so the extension can stay installed either way. With Nektar's telemetry on, it
sends back the trace the prompt came in, so the hand-over shows in it (see
[Telemetry](observability.md#traces)).

With ComfyUI's address set, a skill can carry a workflow for the model to make pictures with:
see [Skills](skills.md#pictures-with-comfyui).
