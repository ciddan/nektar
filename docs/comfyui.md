# ComfyUI on the same GPU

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

With ComfyUI's address set, a skill can carry a workflow for the model to make pictures with:
see [Skills](skills.md#pictures-with-comfyui).
