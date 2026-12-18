# Routes for other apps

Nektar keeps a few routes steady for other programs, such as
[Loom](https://github.com/ciddan/loom-game-engine): besides `/v1/` for text, the ones under
`/apps` described here. Their version goes up when one of them changes in a way an app would
notice, and Nektar's tests pin each of them.

## Keys

Every request under `/apps` brings an app's key, from this machine too:

```
Authorization: Bearer nk_...
```

(`X-Api-Key: nk_...` will do as well.) Settings → Apps in Nektar makes an app and its key, and
shows the key once: Nektar keeps only its hash, so a lost key is made anew, which stops the old
one. A missing or wrong key gets 401, with `WWW-Authenticate: Bearer`.

An app sees and runs only the skills offered to it: a skill is offered to apps in the skill
library ("Offered to apps"). Another skill is, for that app, not there. A run belongs to the app
that started it: another app's key gets 404 for its events, pictures and stop.

The same key opens the rest of Nektar's API (`/v1/`, `/health`, ...) from another machine, where
those ask for one too; see
[The API from another machine](running.md#the-api-from-another-machine). On this machine they
ask for none. The key goes no further than Nektar: it's taken off the request before it reaches
a runner.

From another machine, a caller also uses a name `--allow-host` gives, as for any API route.

A refusal is `{"error": {"message": "..."}}` with an HTTP status that fits: 400 for a request
that can't be run as asked, 401 for a missing or wrong key, 404 for a skill, file or run that
isn't there, 409 when ComfyUI's address isn't set, 502 when ComfyUI refuses the workflow.

## The version

`GET /apps` answers `{"version": 2, "app": "Loom"}`: the version, and the name of the app whose
key the request brought, which also tells an app its key works. An app checks it before anything
else, and says which version it needs when it gets another.

Version 2 (December 2026) asks every request for an app's key, and shows an app only the skills
offered to it. Version 1 asked for none.

## Workflows

A skill's ComfyUI workflow is run as the chat's `generate_image` runs it: the app gives values
for its slots (see [Pictures with ComfyUI](skills.md#pictures-with-comfyui)), Nektar checks each
against what ComfyUI's node takes and its own limits, picks a seed for a seed of -1, and queues
the workflow. LoRAs are taken by name, as the model gives them; so is a file of a list, without
its folder and extension.

An app runs the workflows of the skills offered to it. Offering a skill to an app doesn't keep it
from the chat's model: marking it for the user to choose only (`manual`, "Only when I choose it")
does. A skill that is both is the app's alone.

- `GET /apps/workflows`: the workflows of the skills offered to the app:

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
