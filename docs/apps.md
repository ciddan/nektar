# Routes for other apps

Nektar keeps a few routes steady for other programs, such as
[Loom](https://github.com/ciddan/loom-game-engine): besides `/v1/` for text, the ones under
`/apps` described here. Their version goes up when one of them changes in a way an app would
notice, and Nektar's tests pin each of them.

Like `/v1/`, they answer any program on this machine, and other machines too when Nektar
serves on another address (`--listen`; see
[The API from another machine](running.md#the-api-from-another-machine)). They need no page
header, but a caller from another machine must use a name `--allow-host` gives.

A refusal is `{"error": {"message": "..."}}` with an HTTP status that fits: 400 for a request
that can't be run as asked, 404 for a skill, file or run that isn't there, 409 when ComfyUI's
address isn't set, 502 when ComfyUI refuses the workflow.

## The version

`GET /apps` answers `{"version": 1}`. An app checks it before anything else, and says which
version it needs when it gets another.

## Workflows

A skill's ComfyUI workflow is run as the chat's `generate_image` runs it: the app gives values
for its slots (see [Pictures with ComfyUI](skills.md#pictures-with-comfyui)), Nektar checks each
against what ComfyUI's node takes and its own limits, picks a seed for a seed of -1, and queues
the workflow. LoRAs are taken by name, as the model gives them; so is a file of a list, without
its folder and extension.

An app may run the workflows of any skill. A skill marked for the user to choose only (`manual`)
is never offered to the model, which keeps an app's own workflows out of the chats.

- `GET /apps/workflows`: each skill's workflows:

  ```json
  {"comfyui": true, "workflows": [
    {"skill": "Krea 2 pictures", "skill_id": "...", "manual": false, "file": "krea2.json",
     "slots": [{"name": "prompt", "default": "", "takes": "text", "kind": {"type": "text"}}]}
  ]}
  ```

  `kind` is `{"type": "whole" | "number", "min", "max"}`, `{"type": "text"}`,
  `{"type": "yes_no"}`, `{"type": "choice", "choices"}`, `{"type": "loras"}` or
  `{"type": "picture"}`, and `takes` says the same in words. Without ComfyUI (`"comfyui":
  false`), the slots have their names and defaults only. A workflow that can't run has an
  `error` in place of its slots.

- `POST /apps/runs {"skill", "file", "slots"}`: `skill` is the skill's name (case aside) or id,
  `file` the workflow's name in it, and `slots` the values to set; a slot left out keeps the
  file's value. A slot that takes a picture can't be given one yet: it is left out, and its node
  bypassed. Answers `{"run": "<id>", "slots": {...}}`, the values set.

- `GET /apps/runs/{run}/events`: server-sent events, each a `data:` line of JSON, from where the
  run is now until it ends:

  - `{"state": "queued", "ahead": 2}`: waiting in ComfyUI's queue, behind so many jobs.
  - `{"state": "running", "node": "KSampler", "steps": [3, 8]}`: the node it is on, by its title,
    and a sampler's steps (`null` for a node without).
  - `{"preview": "data:image/jpeg;base64,..."}`: a preview of the picture being made.
  - Last, one of `{"state": "done", "pictures": [{"name", "mime", "size", "url"}]}`,
    `{"state": "failed", "error": "..."}` or `{"state": "stopped"}`.

  The stream may be opened more than once; each begins with where the run is.

- `GET /apps/runs/{run}/pictures/{n}`: the `n`th picture's bytes, with its type. The `url` of a
  picture in the `done` event is this route.

- `POST /apps/runs/{run}/stop`: takes the run off ComfyUI's queue, or interrupts it; its events
  end with `stopped`. Answers 204.

A run may take 10 minutes, as one of the chat's may. Nektar keeps a run, with its pictures, for
10 minutes after it ends; it keeps nothing of it in the chats or on disk.

With the GPU handed over between llama.cpp and ComfyUI (`hand_over`; see
[ComfyUI on the same GPU](comfyui.md)), `nektar_gpu` frees the chat model before each run, as
for any workflow ComfyUI is given.
