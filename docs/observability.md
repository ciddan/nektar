# Telemetry: traces, metrics and logs

`nektar-server`, and the desktop app's server, can send what they do to stores on your network:
traces to Tempo, metrics to VictoriaMetrics and logs to VictoriaLogs, all read in Grafana. It is
off until the config file turns it on. Nothing then leaves Nektar for them, and nothing extra is
added to Nektar's own requests.

It sends ids, names, counts and durations. Nothing a chat says goes out: not the messages, the
prompts, the replies, the tools' arguments or results, the pages read, or the code run.

## Turning it on

Add a `[telemetry]` table to `~/.config/nektar/config.toml` (the file `NEKTAR_CONFIG` names, if
any), then start Nektar again. The file is read once, at start.

```toml
[telemetry]
enabled = true
address = "http://192.168.50.10"   # the stores' machine
```

With `address`, each store is at its usual port and path on that machine:

| Store | Its URL, from `address` |
|---|---|
| Tempo (traces) | `:4318/v1/traces` |
| VictoriaMetrics (metrics) | `:8428/opentelemetry/v1/metrics` |
| VictoriaLogs (logs) | `:9428/insert/opentelemetry/v1/logs` |

`traces_url`, `metrics_url` and `logs_url` name any of them in full instead. Without `address`,
all three are needed. The stores are on your network, so no key or token is sent.

The rest is optional. Each has a default, and a value outside its bounds makes Nektar ignore the
whole table, say why on stderr, and send nothing:

| Key | Default | Bounds | What it does |
|---|---|---|---|
| `span_queue` | 2048 | 256–65,536 | spans waiting to be sent, at most; more are dropped |
| `log_queue` | 2048 | 256–65,536 | log records waiting to be sent, at most; more are dropped |
| `export_timeout_s` | 5 | 1–30 | how long one export may take before it's dropped |
| `metric_interval_s` | 30 | 10–300 | how often metrics are sent |
| `sampling_percent` | 100 | 1–100 | the share of new traces kept; a trace a caller started keeps the caller's choice |

Settings → Server → Telemetry shows what was applied at start and where each signal goes. It
also says when the file has changed since, and needs a restart. Nothing is set there.

Telemetry never makes Nektar wait. Spans and logs leave in batches, from queues of their own;
a full queue drops what comes next. An export that fails or takes too long is dropped and not
tried again. What was dropped is counted, and stderr says so at most once a minute:
`nektar: telemetry dropped 40 spans, 5 metrics exports in the last minute`.

## Running the stores

The stores and Grafana run together with docker compose, as set up in `deploy/observability/`;
its README says how to start them and open the dashboard. Point `address` at the machine they
run on.

## What is sent

### Traces

Each request to Nektar has a span named by its route, such as `POST /v1/chat/completions`, with
its method, route, status and the app that sent it (by its name in Settings → Apps, never its
key). A caller that sends a W3C `traceparent` header, such as Loom, has the request's span join
its trace.

What Nektar does in a request, or starts from one, has spans under it:

| Span | Attributes |
|---|---|
| `chat turn`: a chat's turn, which runs on after its request has answered | `nektar.chat.id`, `nektar.turn.id`, `nektar.turn.kind`, `gen_ai.request.model`, `nektar.runner`, `nektar.reasoning`, `nektar.rounds`, `nektar.steers` (the times the user steered it), `nektar.skipped` (the tool calls left out for that), `nektar.retries` (the model calls made again after one that failed for now), `nektar.loops` (the times the model went round in circles), `nektar.finish`, `nektar.outcome` |
| `summarize`, `make room`: the context made to fit | `nektar.messages`, `nektar.cleared` |
| `round`: one of the turn's model rounds | `nektar.round` |
| `execute_tool <tool>`: a tool call | `gen_ai.tool.name`, `nektar.outcome` (`unreadable`: its arguments were cut off or weren't JSON, so it wasn't run), and for one that opens a link, `server.address` (the host only) |
| `chat <model>`: a model call, a turn's or an app's, from the model's load to the reply's end | `gen_ai.request.model`, `nektar.runner`, `nektar.load_s`, `nektar.first_token_s`, `gen_ai.usage.input_tokens`, `gen_ai.usage.output_tokens`, `nektar.outcome` (`done`; `stopped`; `failed`, also for a reply that broke off before the model was done) |
| `model load`, `model unload` | `gen_ai.request.model`, `nektar.runner`, `nektar.reason`: `asked`, `woken`, `switch`, `gpu handover`, `removed` |
| `take back the GPU`: a llama.cpp reply waiting for ComfyUI's work and its models freed | |
| `picture run`: an app's run of a workflow, which runs on after its request; with `prepare`, `queued`, `running` and `collect pictures` | `nektar.run.id`, `nektar.app`, `nektar.workflow`, `comfy.prompt_id`, `nektar.outcome` |
| `gpu handover`: ComfyUI's `POST /gpu/free`; with `wait for replies` and `free model` | `comfy.prompt_id` |
| `speech <voice>`: Kokoro making one piece of a text; never the text | `nektar.voice`, `nektar.characters`, `nektar.audio_s`, `nektar.outcome` |
| `speech session`: a chat reply, or a turn's in a chat that reads aloud, spoken as it's written, which goes on after its request has answered; the pieces' spans are under it | `nektar.voice`, `nektar.sentences`, `nektar.characters`, `nektar.audio_s`, `nektar.outcome` (`done`, `stopped`, `failed`) |
| `sandbox run` | `nektar.language`, `nektar.fresh`, `process.exit.code`, `nektar.limit` (`time`, `memory`, `room`), `nektar.outcome` |
| `clone`, `install packages` | `server.address` (the host only), `nektar.installer`, `nektar.packages`, `nektar.size`, `nektar.outcome` |
| `GET`, `POST`, ...: Nektar's own call to a runner, ComfyUI, Hugging Face, a search engine or a page | `server.address` (the host only), `http.response.status_code` |

A message sent from the chat's queue runs after the request that queued it has answered: its
turn begins a trace of its own, linked to that request's span. One that steers the reply being
written has no turn of its own: that reply's `chat turn` is linked to the request's span. A
spoken reply's `speech session` begins a trace of its own too, linked to the span of the chat
request or turn whose reply it reads.

Nektar's calls to addresses on this machine or its network (loopback, private and Tailscale
addresses, `localhost`) carry a `traceparent` header, so a runner that traces joins the trace.
Calls to the internet carry none: a site gets no id that could tie a chat's requests together.

ComfyUI is given the trace a prompt was sent in, in the prompt's `extra_data`
(`nektar_traceparent`). The `nektar_gpu` extension sends it back with `POST /gpu/free`, with the
prompt's id, so the GPU's hand-over shows in that trace. With an older copy of the extension,
the hand-over is a trace of its own.

### Metrics

No metric is labelled by an id: chats, turns and runs are named in traces and logs only.

| Metric | Kind | Labels |
|---|---|---|
| `http.server.request.duration` | histogram, s | `http.route`, `http.request.method`, `http.response.status_code`, `nektar.app` |
| `nektar.turn.duration` | histogram, s | `gen_ai.request.model`, `nektar.runner`, `nektar.outcome` (`done`, `stopped`, `failed`) |
| `nektar.turn.time_to_first_token` | histogram, s | `gen_ai.request.model`, `nektar.runner` |
| `nektar.turn.tokens_per_second` | histogram, tokens/s | `gen_ai.request.model`, `nektar.runner` |
| `nektar.tokens` | counter, tokens | `gen_ai.request.model`, `nektar.runner`, `gen_ai.token.type` (`input`, `output`) |
| `nektar.tool.duration` | histogram, s | `gen_ai.tool.name`, `nektar.outcome` (`ok`, `stopped`, `steered`, `failed`, `unreadable`) |
| `nektar.model.load.duration` | histogram, s | `gen_ai.request.model`, `nektar.runner`, `nektar.reason` |
| `nektar.model.loaded` | gauge, 1 or 0 | `gen_ai.request.model`, `nektar.runner` |
| `nektar.gpu.handover.wait` | histogram, s | |
| `nektar.gpu.handover.duration` | histogram, s | |
| `nektar.picture_run.queue_wait` | histogram, s | `nektar.app`, `nektar.workflow` |
| `nektar.picture_run.duration` | histogram, s | `nektar.app`, `nektar.workflow`, `nektar.outcome` |
| `nektar.speech.synthesis.duration` | histogram, s | `nektar.outcome` (`done`, `failed`) |
| `nektar.speech.real_time_factor` | histogram, 1 | |
| `nektar.speech.time_to_first_audio` | histogram, s | |
| `nektar.sandbox.run.duration` | histogram, s | `nektar.language`, `nektar.outcome` (`ok`, `error`, `stopped`, `failed`) |
| `nektar.sandbox.limits_hit` | counter | `nektar.language`, `nektar.limit` |
| `nektar.turn.queue.length` | gauge | |

A count of each is its histogram's count. FastFlowLM loads its models itself, so its loads show
in the model call's `nektar.load_s`, not as `model load`. The same goes for a llama.cpp model put
to sleep when idle (`--sleep-idle-seconds`), until a request wakes it.

### Logs

Nektar's own log lines, from `info` up, are sent with the trace and span they were written in.
Lines that name a chat's files, pages or packages are kept on stderr and not sent.

## The header from callers

Any caller's `traceparent` is accepted. It decides only which trace the request's spans join,
and nothing else about the request. With telemetry off, it is ignored, and nothing is added to
Nektar's own calls.
