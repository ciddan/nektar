# Speech

Nektar reads text aloud with [Kokoro](https://huggingface.co/hexgrad/Kokoro-82M), a small
text-to-speech model that runs on the CPU, so the GPU stays the chat model's. Nektar doesn't
install Kokoro: it runs a Kokoro server you have, or uses one started elsewhere, and speaks
through it at `POST /v1/audio/speech`, in OpenAI's shape.

Nektar's server of choice is [**Kokoro-FastAPI**](https://github.com/remsky/Kokoro-FastAPI), in
its CPU image (`ghcr.io/remsky/kokoro-fastapi-cpu`). It runs PyTorch, which takes
`OMP_NUM_THREADS`. [**Kokoros**](https://github.com/lucasjinreal/Kokoros), in Rust with ONNX
Runtime, works too, but its streamed audio pauses where its pieces of about ten words join, and
it was 12–14% slower (December 2026).

What 2 threads cost, on the workstation (Ryzen 7 9800X3D) with Gemma 4 writing on the GPU and
Kokoro-FastAPI reading without a break: Gemma wrote 11.5% slower (58.1 to 51.4 tokens a second),
Kokoro made audio in 0.28 of its playing time, and a sentence's first audio came after about
1.7 s.

## Running Kokoro

Nektar starts Kokoro in the desktop app, or with `--start-kokoro`, from the command in the
config file (`~/.config/nektar/config.toml`), and stops it when it quits:

```toml
[kokoro_server]
command = "podman run --rm --init --replace --name nektar-kokoro -p 127.0.0.1:{port}:8880 --cpus {threads} -e OMP_NUM_THREADS={threads} -e ENABLE_WEB_PLAYER=false ghcr.io/remsky/kokoro-fastapi-cpu:v0.10.0"
```

`--init` puts a small init process in front of the server, which passes on the signal Nektar stops
it with: a server running as a container's first process may ignore it (Kokoros does), and the
container would outlive Nektar. `--replace` takes the place of one left from an earlier run.
`-e OMP_NUM_THREADS={threads}` holds PyTorch to the thread count, and `--cpus {threads}` caps the
CPU time the container gets. Neither pins it to particular cores: rootless podman can't
(`--cpuset-cpus` needs the cpuset controller, which systemd doesn't hand to users), and a
`taskset` in front of `podman run` doesn't reach the container. `-e ENABLE_WEB_PLAYER=false`
leaves out Kokoro-FastAPI's own web player at `/web/`, which Nektar doesn't use.

Kokoros, if you'd rather, pinned to two cores:

```toml
[kokoro_server]
command = "taskset -c 0-1 /home/me/src/Kokoros/target/release/koko openai --ip 127.0.0.1 --port {port}"
```

It ignores `OMP_NUM_THREADS` and starts as many threads as it likes, so only pinning caps it: in
its image, held by `--cpus` alone, its threads wait on each other, and a sentence's first audio
took twice as long on a laptop.

Nektar fills in `{port}` (a free port on 127.0.0.1, which the command must name) and
`{threads}` (Settings' thread count), and also sets `OMP_NUM_THREADS` and `MKL_NUM_THREADS` to the
thread count for the command. As with llama-server's, only the config file sets the command:
Settings can't choose a program to run. Kokoro's output goes to `kokoro.log` in Nektar's state
folder (`~/.local/state/nektar/`).

Nektar waits for Kokoro to list its voices before it sends it text: a first request after Nektar
starts waits for Kokoro to start, for up to two minutes. A first run of a container image
downloads it first, which can take longer, so pull it beforehand (`podman pull ...`).

A Kokoro started elsewhere (a container of its own, another machine) is used as it is, and
Nektar never starts or stops it:

```toml
[kokoro_server]
url = "http://127.0.0.1:8880"
```

or `--kokoro-url` / `NEKTAR_KOKORO_URL`, which wins over the config file. Without a command or
a URL, speech is off, and `/v1/audio/speech` answers 503.

## Settings → Speech

Whether Kokoro starts with Nektar, and **Start** or **Restart**; the default voice, with a sample
to hear it; and three numbers, each saved in `[kokoro_server]`:

| Setting | Key | Default | Range | What it does |
|---|---|---|---|---|
| Voice | `voice` | `af_nicole` | | the voice for a request that names none; a blend works too |
| Speed | `speed` | 1.2 | 0.25–4 | the speed for a request that gives none; 1 is Kokoro's own pace |
| CPU threads | `threads` | 2 | 1–64 | `{threads}` in the command, and `OMP_NUM_THREADS`; a change restarts Kokoro |
| Made ahead | `ahead_seconds` | 10 | 2–600 | how much audio, in seconds, Kokoro makes ahead of the listener at most |
| Longest text | `max_chars` | 20000 | 100–1000000 | the most characters a request may send |

Voices are Kokoro's: `af_nicole`, `af_heart`, `am_michael`, `bm_george` and the rest (the first letter is the
accent, `a` American and `b` British; the second is `f` or `m`). Blends are written as the server
takes them: `af_bella(2)+af_sky(1)` for Kokoro-FastAPI, `af_sarah.4+af_nicole.6` for Kokoros.

## Reading aloud in Nektar's page

Where speech is set up, Kokoro started by Nektar or elsewhere, each reply has a speaker button
beside its copy button. It reads the reply's answer aloud in Settings' voice and speed, without
its reasoning or work, through `POST /v1/audio/speech`; clicking it again stops it, and hangs up
Kokoro. One reply is read at a time: reading another stops the one before.

**Read replies aloud** in the message box's + menu reads a chat's replies as they're written, as
`speak` does below. It's kept with the chat, so the chat's queued messages are read too, and a
page that opens the chat later finds it on. A reply's speaker button stops its reading. When
Kokoro has stopped, the reply says why under it and is written as without it.

The page plays the audio as it comes: raw PCM, put into Web Audio parts back to back. It reads
the stream as fast as it comes and leaves the pacing to the server's **Made ahead**: a page that
isn't shown has its timers slowed, so a player that waited on one could run out of audio. A page that opens a reply's audio when another page
already has gets nothing: it's heard where the reply was sent from.

## The routes

### `POST /v1/audio/speech`

```json
{"model": "kokoro", "input": "Rain had followed them from the coast.", "voice": "bm_george",
 "speed": 1.0, "response_format": "pcm"}
```

- `input`: the text, Markdown or plain, at most `max_chars` characters. Required.
- `voice`: a voice or a blend, Settings' when left out.
- `speed`: 0.25 to 4, Settings' when left out.
- `response_format`: `pcm` (the default) or `wav`. Others get 400.
- `model` is ignored: there is one.

The answer streams as it's made. `pcm` is raw 16-bit little-endian mono at 24 kHz
(`Content-Type: audio/pcm`, `X-Sample-Rate: 24000`). `wav` is the same audio behind a WAV header
whose sizes say "unknown" (`0xFFFFFFFF`), as a stream's must: browsers, mpv and ffplay play it as
it comes.

Nektar reads the text as a person would read it aloud: headings, list items and paragraphs as
sentences; emphasis, links and inline code as their words; code blocks, math, tables' rules and
pictures not at all. It cuts the text into pieces of a sentence or two (a long sentence at a
comma) and has Kokoro make them in order, so the first audio comes after the first piece, not
the whole text. The first piece is kept short: when the first sentence has a comma after at
least four words, it ends there.

Kokoro makes one piece at a time across everything being said, so two listeners can't double its
share of the CPU: their texts take turns, a piece each. It keeps at most `ahead_seconds` of audio
ahead of the listener, counting from when the listener got its first audio, as if they played it
as it came: a long text isn't made all at once while it's only being listened to. Hanging up
stops it.

A refusal comes before any audio, as `{"error": {"message": "..."}}`: 400 for a request that
can't be said (no `input`, too long, nothing to say once code and markup are left out, another
format), 503 when Kokoro is off or doesn't start, and 502 when it refuses the first piece (an
unknown voice, with Kokoro's own words). Kokoros refuses no voice: given one it doesn't have, it
speaks in another. A piece that fails after the audio has begun ends the
response early.

### A chat reply, spoken as it's written

A streamed `POST /v1/chat/completions` with Nektar's own `speak` has its reply read aloud while
it's written, without the client sending its text back:

```json
{"model": "...", "messages": [...], "stream": true,
 "speak": {"voice": "bm_george", "speed": 1.0}}
```

`speak` is `{}` for Settings' voice and speed, or names either. It needs `"stream": true`
(else 400), and never reaches the model's runner. Before the reply's first piece, after any
`nektar.load` events, the stream says where the audio is:

```
data: {"object": "nektar.speech", "id": "sp_...", "format": "pcm", "sample_rate": 24000}
```

or, when Kokoro is off or has stopped, why there is none, and the text goes on as without
`speak`:

```
data: {"object": "nektar.speech", "error": {"message": "Speech is off: ..."}}
```

Nektar reads the reply's text from its own events as they pass: `content` only, not reasoning
(the runner's field for it, or `<think>` in the content) or tool calls. It cuts and cleans it as
it does `input`, so Kokoro has the first piece as soon as the reply has written it.

`GET /v1/audio/speech/{id}` plays it, raw PCM as above, or a WAV file with
`?response_format=wav`. The reply doesn't wait for its audio: its stream ends when its text ends,
and the audio goes on. So the reply holds the GPU no longer than without `speak`, and a client's
next request needn't wait for the voice.

- A reply that fails or is stopped ends its speech: what was made stays playable, and nothing
  more is made.
- The audio is the app's that asked for it: another app's key, or none, gets 404. It's listened
  to once; a second `GET` gets 404.
- Kokoro works ahead of the listener as for `POST /v1/audio/speech`. Before the audio is opened,
  it makes up to `ahead_seconds` of it and waits. Audio not opened within two minutes of the
  reply's start is dropped (404).
- Hanging up the audio stops Kokoro, as for `POST /v1/audio/speech`.
- A piece Kokoro fails ends the audio early.

A turn in Nektar's page is read the same way when its chat reads aloud: the turn's events say
`{"type": "speech", "id": "sp_..."}` after its start, or `{"type": "speech", "error": "..."}`,
and the page plays the session. The page's session has no app's key: it's any keyless caller's.

### `GET /v1/audio/voices`

Kokoro's voices, and the one a request without `voice` gets:

```json
{"voices": [{"id": "af_heart", "default": false}, {"id": "af_nicole", "default": true}],
 "default": "af_nicole"}
```

OpenAI has no such route. `/v1/models` lists chat models only.

The routes are under `/v1/`, so they take an app's key from another machine, as the rest of
the API does ([The API from another machine](running.md#the-api-from-another-machine)), and
none on this one.
