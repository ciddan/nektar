# How the server talks to the runners

The Rust server adapts FastFlowLM's OpenAI API for the page.

- A route "for the page only" (`/web/`, `/sandbox`, `/flm/`, `/models/sampling`, `/remote`,
  `/runpod`, `/llama/`, `/store/`, `/turns`, `/jobs`, `/queue`) answers a caller on this machine, under the
  page's own name and, when it sends one, the page's `Origin`, and only with the page's
  `X-Nektar-UI: 1` header, on every method: a `GET` or `HEAD` too. Another site can make a
  browser send a `GET` without asking (an `<img src>`), and though it can't read the answer,
  the server would still act on it, such as search the web or look up Hugging Face. Outside
  `/store/`, `/turns`, `/jobs` and `/queue`, a change sends a JSON body as well. Anything else
  gets a 403. A few reads are the exception, as an `<img>` or a link can't send a header: the
  pictures the page shows (`/store/attachments/{hash}`, `/preview` and `/thumb`) and the files
  the browser saves, below. They answer the page's name to any request the browser doesn't say
  (`Sec-Fetch-Site`) comes from another site. The page sends the header on every other request,
  so it reads server-sent events with `fetch`, not `EventSource`, which can't.
- Nektar serves on loopback, unless `--listen` (`NEKTAR_LISTEN`) names another address. Then
  other machines reach the routes any program may use (`/v1/`, `/health`, `/server`,
  `/profile`, `/gpu/free`, `/apps`), under a name `--allow-host` gives; the routes for the page only
  refuse them, as their caller isn't on this machine.
- Who brings an app's key (`Authorization: Bearer nk_...` or `X-Api-Key`; Settings → Apps makes
  them, store/apps.rs keeps their hashes), on the routes any program may use:

  | Request | Key |
  |---|---|
  | the page's own (from it, with its header), here or through a proxy here | none |
  | under `/apps` | an app's, always |
  | any other, from this machine under a loopback name | none |
  | any other, from elsewhere: another machine, or a proxy here under an `--allow-host` name | an app's |

  A missing or wrong key gets 401 with `WWW-Authenticate: Bearer`. A key taken is removed from
  the request, so no runner sees it; the request gets FLM's key as the page's do
  (`guards.rs`). Under `/apps` the app rides on the request, which shows it only the skills
  offered to it.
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
- Each model's sampling settings (`temperature`, `top_k`, `top_p`, `min_p`,
  `repetition_penalty`) go into every chat request for it, `/v1/responses`' too, as request
  fields: FLM, llama-server and most remote APIs read them per request, so a change reloads
  nothing. They fill in what a request leaves out; a field the request sets keeps its value.
  A turn the server writes takes the model's own temperature in place of the page's one, which
  is for the models without their own. A setting a model doesn't have isn't sent, and its
  runner's default holds: llama-server's, FLM's for that model, or the API's. llama-server gets
  the penalty as `repeat_penalty`. A request may name its penalty either way: it goes on under
  the runner's name, as the request's own. `GET /models/sampling` lists them by model, and
  `POST /models/sampling {"model", ...}` sets one model's, a field left out or null being
  unset; they're the page's only, and kept in the store.
- A streamed chat for a llama.cpp model the router hasn't loaded begins with a
  `{"object": "nektar.load", "state": "loading"}` event and another with `"loaded"` and
  `load_s` once the model is in memory, so the page can show the load. A load that fails then
  arrives as an event with an `error`. Stopping a reply closes the
  connection to FLM, which stops it.
- A streamed chat with Nektar's own `"speak": {}` has its reply read aloud as it's written: a
  `{"object": "nektar.speech", "id": "sp_..."}` event before its first piece says where the
  audio is (`GET /v1/audio/speech/{id}`), and `speak` never reaches the runner. See
  [Speech](speech.md#a-chat-reply-spoken-as-its-written).
- `/apps` and the routes under it are for other apps: their version, and runs of a skill's
  ComfyUI workflow, followed as server-sent events. They're written down in [apps.md](apps.md).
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
- `/kokoro/serve`, `/kokoro/serve/settings` and `/kokoro/serve/restart` are Settings → Speech's,
  for the page only, like `/llama/serve`'s; the settings don't take the command. The speech
  itself, `/v1/audio/speech`, `/v1/audio/speech/{id}` and `/v1/audio/voices`, is Nektar's own, not a runner's: see
  [Speech](speech.md).
- `/remote` and `/remote/settings` are the Remote API card's, for the page only: the settings,
  whether there is a key (never the key), and whether the API answers.
- `/runpod`, `/runpod/account`, `/runpod/settings` and `/runpod/pods` are the RunPod card's, for
  the page only: the settings and whether there is a key (never the key), and, asked of RunPod each
  time, the balance, the template with what it lacks, the GPUs to rent, and pods named as Nektar's
  that it doesn't know. `GET /runpod/pods` is the latest rental, null without one, with the address
  and password of AI Toolkit on its pod; `POST /runpod/pods` with `gpus` (`[{"id", "price"}]`) and
  `cap_usd` approves one, which costs money, and is a 409 while another is open; `POST
  /runpod/pods/{id}/cap` with `cap_usd` lets it cost more, never less; `POST
  /runpod/pods/{id}/end` ends it, and its pod once what was trained is fetched, or at once with
  `without_files`; `POST /runpod/pods/{id}/fetch` starts a pod that is `stuck`, stopped with files
  on it, again for them, which costs money: up to `cap_usd` in all, if given. See [Training LoRAs on RunPod](training.md).
- `/trainings` is what is trained there, for the page only too. `GET` answers the latest 50 and
  every other with files here, the newest first. `POST` with `trainings` (`[{"file", "name", "overrides", "keep_optimizer"}]`, `file` being a stored
  zip's hash) and `overrides` for all of them puts them in the queue, all or none: a 400 has all
  that is wrong in `problems`. It rents nothing. `POST /trainings/{id}/stop` stops one. `GET
  /trainings/paces` is how long trainings have taken on each GPU.
- `/trainings/{id}/files` is what a training made that is here, for the page only: its files (`run`,
  `name`, `kind`, `step`, `size`, and `comfy`, its path among ComfyUI's LoRAs) and the samples' prompts. `GET /trainings/{id}/files/{run}/{name}`
  is one of them, with `?save=true` to save it. `POST /trainings/{id}/files/delete` with `files`
  (`[{"run", "name"}]`) deletes these, all or none.
- `GET /trainings/comfyui` is where in ComfyUI a trained LoRA can go, as LoraManager says: its LoRA
  folders (`roots`), the `folders` in them, Settings' `folder`, and the `problem` when none can.
  `POST /trainings/{id}/comfyui` with a checkpoint's `run` and `name`, `as`, `root`, `folder` and
  `preview` (a sample's `run` and `name`, or null) copies it there: a 409 says why not, and `notice`
  what is left to do. `POST /trainings/{id}/comfyui/preview` gives one there another `preview`. For
  the page only.
- `/trainings/asks/{id}/approve` and `/reject` settle what a chat's model asked to train, for the
  page only: `GET /trainings?ask=` lists it. Approving with `rent` (`gpus` and `cap_usd`, as above)
  rents a pod, which costs money; without it, they join the pod there is, with a higher cap if
  `cap_usd` is given. `GET /trainings/notes?after=` is the notes of trainings put in chats since the
  `after` it last answered; `missed` says that older ones are no longer listed.
- `GET /store/attachments/{hash}/download?name=...` is a stored file for the browser to save under
  that name, a picture too, sent as it is read from the disk. `GET
  /store/conversations/{id}/export?as=markdown|json` is a conversation's shown branch as one
  file, named after its title, with its pictures in it; a reply being written is in it as last
  saved. The page links to both, so the browser downloads them itself. Their
  `Content-Disposition` is always `attachment`. A file that isn't there is a 404, as is a
  conversation in the bin.
- `GET /store/skills/{id}/export` answers a skill and its files as a zip file
  (`application/zip`), and `POST /store/skills` with such a zip (`Content-Type:
  application/zip`, at most 64 MB) saves the skill it holds as a new one and answers it, as
  `GET /store/skills` lists it. The import is for the page only, as the rest of `/store/`;
  the page links to the export, as to those above. The export's `Content-Disposition` names it
  from the skill (`filename*` in UTF-8, `filename` in ASCII). The layout, how file names are made safe in it, and what an import refuses (a 400
  that says why) are in [skills.md](skills.md#exporting-and-importing-a-skill). Exporting an
  unknown skill is a 404.
- `GET /store/settings` answers the page's settings as one JSON object. `PATCH /store/settings`
  with an object of the settings that changed, each with its whole new value (`null` is a
  value, not a removal), sets those and leaves the rest as they are stored: it is what the
  page sends, so that a page left open doesn't undo what another device has set since. `PUT
  /store/settings` replaces them all. Both answer 204.
- `GET /store/aliases` answers the message box's shortcuts as `{target: alias}`, each skill's
  by its id and each + menu item's by its own (`menu:web`, `menu:image`, `menu:document`), only
  those that have one. `PUT /store/aliases/{target}` with `{"alias": "us"}` sets one, in lower
  case and without the `/`, and with `null` or `""` clears it; a shortcut another target has is
  a 409, one that isn't one word a 400, and a target that is no skill or menu item a 404
  ([skills.md](skills.md#shortcuts)).
- `GET /store/files` is the Files page's list, a page at a time, of every file the chats'
  messages name, on every branch and fork: what the user attached (a picture once, with its
  original in `also` when one was kept), what a reply's code wrote, what ComfyUI made, and what
  a reply downloaded for its code (`origin` `downloaded`, with the `url` it came from), each
  with its chats and, for a picture, its `width` and `height`. The files are newest first: by
  the time of the first message with each, then by hash. It takes
  - `filter`: `all` (the default), `uploaded`, `generated` (the code's files and ComfyUI's
    pictures) or `downloaded`;
  - `q`: a search, found in a file's name or in the title of a chat it is in, whatever the case;
  - `after`: where the page starts, the `next` of the page before;
  - `limit`: how many files at most, 100 when not said, never more than 500.

  It answers `{"files": [...], "next": "..." | null, "counts": {"all", "uploaded",
  "generated", "downloaded"}, "size": bytes}`: `next` is the last file's place (its time and
  hash), none after the last page; `counts` are how many files the search finds under each
  filter, and `size` the bytes of all those under the filter, the same on every page. As a
  place doesn't move when a file is deleted or added, the pages read one after another have
  each file once and leave none out, whatever changed between them; a file added since is on
  the first page when it is read again. A cursor that names no place, or a filter there isn't,
  is a 400. The files of chats in the bin aren't listed.
  `GET /store/attachments/{hash}/thumb` is a picture as a tile or a row of the Files page shows
  it: a JPEG 480 pixels on its shorter side (and at most 1152 on its longer), PNG when it has
  transparency, made once, from the preview when there is one, and kept beside the previews; the
  picture itself when it is as small, or of a type Nektar doesn't resize. As `/preview`, it
  never changes, and the browser keeps it a week. `GET /store/attachments/{hash}/preview` is a
  picture as the chat shows it: a JPEG at most 1280 pixels wide or tall (PNG when it has
  transparency), or the picture itself when it is small already. It is made as ComfyUI's picture
  comes back, or when first asked for, and both go with the picture. `GET
  /store/attachments/{hash}` is the picture as it was, which the page shows enlarged.
  `POST /store/files/delete {"hashes": [...]}` deletes files from every message of a listed
  chat that names them (a chat in the bin keeps its own): their hashes leave `images`, `files` and an image step's `pictures`, and the message
  keeps a note of each in `deleted` (`{name, mime, picture}`), which the page shows where the
  file was and the model is told of in a line. Then the bytes, the preview and the thumbnail go,
  unless a draft, a queued message, a skill or a chat in the bin still names them. It is refused with a 400, and
  nothing changes, while a reply is being written in one of those chats.
- `GET /store/projects` lists the chat list's projects in the user's order, each with its
  `id`, `name`, `parentId` (the project it is inside, or null at the top), `position`, `created`
  and `count` of chats directly in it. A project can be inside another, at most three levels
  deep. `PUT /store/projects/{id} {"name": "...", "parent": id | null}` makes a project, first
  among its siblings inside `parent` (or at the top), or renames one, which stays where it is; a
  name is trimmed, and an empty one or one over 200 characters is a 400, as is a parent at the
  third level; an unknown parent is a 404. `PUT /store/projects/{id}/parent {"parent": id | null}`
  moves a project, with everything inside it, first among its new siblings; a 400 refuses a move
  into the project itself or anything inside it, or one that would go deeper than three levels.
  `PUT /store/projects/order {"ids": [...]}` puts them in that order, those it doesn't name after,
  as they were; siblings keep the order they have among themselves, so the page sends them all. A
  chat's `projectId` is set when it is first saved or started (a project that isn't there leaves
  it in none) and kept by a fork; after that only `PUT /store/conversations/{id}/project
  {"project": id | null}` moves it, without touching when it was last active. An unknown chat or
  project is a 404. `DELETE /store/projects/{id}` deletes the project and every project inside it,
  and puts every chat in any of them in the bin, in one go; it is refused with a 409, and nothing
  changes, while a reply is being written in one of them.
- The [memories](memories.md): `GET /store/memories` lists those in use (`memories`), those removed
  (`removed`), the model's changes that wait for the user (`waiting`), and the ids that don't fit
  in the budget by the chat's project, under `""` for a chat in none (`left_out`).
  `POST /store/memories {"line": "...", "details": "...", "project_id": id | null}` adds one,
  `PUT /store/memories/{id}` edits it, and `DELETE /store/memories/{id}` puts it among those
  removed; from there `POST /store/memories/{id}/restore` brings it back, and
  `DELETE /store/memories/{id}/removed` deletes it for good, as the server does by itself after
  `binDays`. `GET /store/memory-changes/{id}` answers what the model did, or asked to do, which a
  reply's `memory` step names. `POST` to its `/undo` puts the memory back as it was (a 409 when it
  was changed since), to its `/approve` saves one that waits, as it is with `{}` or as edited with
  `{"memory": {...}}`, and to its `/discard` drops it. A chat's `memories` is false when it has
  them off.
- The bin: `POST /store/conversations/{id}/bin` puts a chat in it, and
  `POST /store/conversations/{id}/restore` takes it out, back into the project it was in when
  that project is still there, else into none (a 404 for a chat that isn't there; binning one
  being answered is a 409). A chat in the bin keeps everything, its messages, draft and files,
  and its code's scratch folder, repositories and packages, but it is out of
  `GET /store/conversations` and its search, its project's `count`, the Files page, and the
  queue and the pending proposals of `GET /store/proposals`. Nothing acts on it: its queued
  messages are held, and a turn of any kind (a compaction too), a message queued, saved or
  deleted in it, a fork of it, a move to a project, a save of it and
  `GET /turns/context?conversation=` are 404s, as is `GET /store/conversations/{id}`; a picture
  made for it in the background still lands on its reply, but brings no note and no look. `GET /store/bin` lists the chats in it, the latest
  binned first, each with `id`, `title`, `created`, `updated`, `promptId`, `binned` (when, in
  milliseconds) and `projectId` (the project it goes back to, null when that is gone).
  `POST /store/bin/empty {"ids": [...]}` deletes for good the chats it names that are in the bin
  (those the page showed, so one binned since stays), and `DELETE /store/conversations/{id}` deletes one chat for
  good, from the bin or the list: with its draft and the files only it names, and its scratch
  folder, repositories and packages. The server also deletes for good, by itself, each chat that
  has been in the bin longer than the page's setting `binDays` (3 days unless set, from 1 to
  30): when it starts, every hour, and before it lists the bin.
