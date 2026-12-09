// Every call the page makes to its backend goes through here, so the transport can change
// (today HTTP to nektar's Python server; later Tauri's core) without touching the views.

/** The runner a model is on: FastFlowLM on the NPU, llama.cpp, or an OpenAI-compatible API
 * elsewhere. */
export type Runner = 'flm' | 'llama.cpp' | 'remote'

export interface Model {
  id: string
  capabilities?: string[]
  context_length?: number
  input_modalities?: string[]
  runner?: Runner
  /** llama.cpp's: in memory now */
  loaded?: boolean
  /** llama.cpp's: the name it was registered under; the remote API's: the name it lists */
  name?: string
  /** the remote API's: what the settings call the API */
  runner_name?: string
}

// ---- llama.cpp's models, as Nektar registered them (/llama/)

export type LlamaRole = 'model' | 'projector' | 'draft'

/** What a model's GGUF header says about it. */
export interface LlamaFacts {
  architecture?: string
  name?: string
  /** general.basename, such as gemma-4 */
  base_name?: string
  size_label?: string
  quantization?: string
  /** the context it was trained with */
  context_length?: number
  experts?: number
  experts_used?: number
  /** its chat template turns thinking on and off */
  thinks: boolean
}

/** What a KV cache holds each number in: 16 bits, or quantized to 8 or 4. */
export type KvCache = 'f16' | 'q8_0' | 'q4_0'

/** How a llama.cpp model runs. */
export interface LlamaRunOptions {
  context: number
  kv_cache: KvCache
  /** where it runs: the CPU for a model the GPU can't map */
  device: 'gpu' | 'cpu'
  /** speculative decoding with its draft model */
  speculative: boolean
  /** any other llama-server options, as they're typed */
  extra_args: string
}

export interface LlamaModel {
  id: string
  name: string
  files: { role: LlamaRole; path: string; size: number }[]
  source: { kind: 'local' } | { kind: 'huggingface'; repo: string; revision: string }
  facts: LlamaFacts
  options: LlamaRunOptions
  added: number
  /** its files are there, at their sizes */
  installed: boolean
  missing: string[]
  size: number
  /** the router lists it: it was started with the presets since the model was added */
  in_router: boolean
  loaded: boolean
}

export interface LlamaListing {
  /** nektar has a llama-server: one it runs, or one started elsewhere */
  configured: boolean
  /** nektar runs it, and starts it again when the models change */
  managed: boolean
  store: string
  presets: string
  presets_current: boolean
  models: LlamaModel[]
  /** the router's own models, from presets nektar didn't write */
  router_models: Model[]
  router_error: string | null
  /** the memory the GPU can map, in bytes, when it says */
  gpu_memory: number | null
  /** whether that is the GPU's own memory (a card's), not the system's it maps (a laptop's) */
  gpu_own_memory: boolean | null
  /** the machine's memory, in bytes */
  ram: number | null
  /** the last download from Hugging Face */
  pull: LlamaPull | null
}

/** A GGUF file in a Hugging Face repository. */
export interface HfFile {
  /** in the repository */
  path: string
  size: number
  sha256: string | null
}

/** One quantization of a model in a repository: a file, or the parts of one. */
export interface HfQuantization {
  label: string
  files: HfFile[]
  size: number
}

/** A Hugging Face repository's GGUF files at its latest commit, grouped. */
export interface HfRepo {
  repo: string
  revision: string
  quantizations: HfQuantization[]
  projectors: HfFile[]
  drafts: HfFile[]
  suggested_id: string
  /** bytes: the machine's memory, what the GPU can map, the models folder's free disk */
  ram: number | null
  gpu_memory: number | null
  /** whether the GPU's memory is its own (a card's), beside the machine's */
  gpu_own_memory: boolean | null
  disk_free: number | null
}

/** What downloading a model from Hugging Face asks for. */
export interface HfPullRequest {
  repo: string
  revision: string
  id: string
  name?: string
  /** the model's file, or its parts, by their paths in the repository */
  model: string[]
  projector?: string
  draft?: string
}

/** A download from Hugging Face. */
export interface LlamaPull {
  id: string
  /** the model's id */
  model: string
  repo: string
  phase: 'downloading' | 'cancelling' | 'verifying' | 'done' | 'failed' | 'cancelled'
  /** the file being fetched or checked */
  file: string | null
  bytes_done: number
  bytes_total: number
  message: string | null
}

/** A GGUF file in a folder, for adding a model. */
export interface LlamaCandidate {
  path: string
  name: string
  size: number
  /** what it looks like; null when its header doesn't read */
  role: LlamaRole | null
  facts: LlamaFacts
  /** a split model's parts */
  parts?: string[]
  error?: string
  suggested_id: string
}

export interface LlamaFolder {
  dir: string
  parent: string | null
  dirs: string[]
  files: LlamaCandidate[]
}

export interface LocalLlamaModel {
  id: string
  name?: string
  model: string
  projector?: string
  draft?: string
}

export interface LibraryModel {
  tag: string
  family: string
  parameters: string | null
  quantization: string | null
  context: number | null
  download_bytes: number | null
  memory_gb: number | null
  vision: boolean
  reasoning: boolean
  audio: boolean
  labels: string[]
  kind: 'chat' | 'embedding' | 'transcription' | 'decision'
  base_model: string | null
  installed: boolean | null
  availability_error: string | null
  on_disk: boolean
  disk_bytes: number | null
  loaded: boolean | null
}

export interface ModelLibrary {
  models: LibraryModel[]
  cli_error: string | null
  loaded_known: boolean
  disk_bytes: number | null
  free_bytes: number | null
  pull: ModelPull | null
  pull_error: string | null
}

export interface ModelPull {
  id: string
  model: string
  phase:
    | 'downloading'
    | 'cancelling'
    | 'verifying'
    | 'done'
    | 'incompatible'
    | 'unconfirmed'
    | 'failed'
    | 'cancelled'
  bytes_done: number
  bytes_total: number | null
  message: string | null
}

export interface ModelRemoval {
  disk_bytes: number | null
  shared: string[]
  dependants: string[]
  loaded: string[] | null
}

export interface Health {
  status: string
  arch: string
  runner?: Runner
  /** which runners answer; llama.cpp's and the remote API's are null when there is none */
  runners?: { flm: boolean; 'llama.cpp': boolean | null; remote?: boolean | null }
  /** what the settings call the remote API */
  remote_name?: string
  model: string | null
  context_tokens: number
  scheduler: {
    active: number
    queued: number
    capacity: number
    completed: number
    failed: number
    cancelled: number
  }
  system?: {
    ram_total_gb: number
    ram_avail_gb: number
    engine_rss_gb: number
    engine_cpu_pct?: number
    cores: number
    /** the GPU, when the driver says how busy it is: busy %, and the memory it holds in GB */
    gpu_busy_pct?: number
    gpu_mem_gb?: number
    gpu_mem_total_gb?: number
    /** whether that memory is the GPU's own (a card's), not the system's it maps */
    gpu_own_memory?: boolean
  }
}

export interface Usage {
  prompt_tokens?: number
  completion_tokens?: number
  prompt_tokens_details?: { cached_tokens?: number }
  load_duration?: number
  prefill_duration_ttft?: number
  decoding_duration?: number
  prefill_speed_tps?: number
  decoding_speed_tps?: number
  flm_prefix_cache?: Record<string, unknown>
}

export interface Turn {
  at: number
  model: string | null
  runner?: Runner
  prompt_tokens: number
  completion_tokens: number
  cached_tokens: number
  wall_s: number
  load_s: number
  prefill_s: number
  decode_s: number
  prefill_tps: number
  decode_tps: number
  prefix_cache: Record<string, unknown> | null
  /** with speculative decoding: tokens drafted, and kept */
  draft_tokens?: number
  draft_accepted?: number
}

/** What llama.cpp ends a reply with, in milliseconds and tokens per second. */
export interface Timings {
  cache_n?: number
  prompt_n?: number
  prompt_ms?: number
  prompt_per_second?: number
  predicted_n?: number
  predicted_ms?: number
  predicted_per_second?: number
  draft_n?: number
  draft_n_accepted?: number
}

export type ContentPart =
  | { type: 'text'; text: string }
  | { type: 'image_url'; image_url: { url: string } }

export interface ToolCall {
  id: string
  type: 'function'
  function: { name: string; arguments: string }
}

export interface ApiMessage {
  role: 'system' | 'user' | 'assistant' | 'tool'
  content: string | ContentPart[]
  reasoning_content?: string
  tool_calls?: ToolCall[]
  tool_call_id?: string
  name?: string
}

export interface ChatRequest {
  model: string
  messages: ApiMessage[]
  temperature?: number
  enable_thinking?: boolean
  max_completion_tokens?: number
  tools?: unknown[]
  tool_choice?: 'auto'
  stream: true
  stream_options?: { include_usage: boolean }
}

/** One event of a streamed chat reply. */
export interface ChatChunk {
  choices?: {
    delta?: {
      content?: string
      reasoning_content?: string
      /** OpenRouter's name for it */
      reasoning?: string
      tool_calls?: {
        index?: number
        id?: string
        function?: { name?: string; arguments?: string }
      }[]
    }
    finish_reason?: string | null
  }[]
  usage?: Usage
  timings?: Timings
  /** "nektar.load": nektar waits for ComfyUI to be done with the GPU (state "waiting"), is
   * loading the model ("loading"), or has ("loaded") */
  object?: string
  state?: 'waiting' | 'loading' | 'loaded'
  load_s?: number
  /** a failure after the reply began, such as a model that couldn't load */
  error?: { message?: string }
}

/** The header the server's page-only routes (/web/, /flm/) require. */
export const PAGE = { 'X-Nektar-UI': '1' }

export async function errorText(r: Response): Promise<string> {
  try {
    const b = (await r.json()) as { error?: { message?: string } | string }
    if (typeof b.error === 'string') return b.error
    return b.error?.message || `${r.status} ${r.statusText}`
  } catch {
    return `${r.status} ${r.statusText}`
  }
}

async function getJson<T>(path: string, headers?: Record<string, string>): Promise<T> {
  const r = await fetch(path, { headers })
  if (!r.ok) throw new Error(await errorText(r))
  return (await r.json()) as T
}

export const health = () => getJson<Health>('/health')

export const models = async () => (await getJson<{ data: Model[] }>('/v1/models')).data ?? []

export const modelLibrary = (fresh = false) =>
  getJson<ModelLibrary>(fresh ? '/flm/models?refresh=1' : '/flm/models', PAGE)

export const removalPreview = (model: string) =>
  getJson<ModelRemoval>('/flm/remove?' + new URLSearchParams({ model }), PAGE)

export async function removeModel(
  model: string,
  preview: ModelRemoval,
): Promise<{ affected: string[] }> {
  const response = await fetch('/flm/remove', {
    method: 'POST',
    headers: { ...PAGE, 'Content-Type': 'application/json' },
    body: JSON.stringify({
      model,
      affected_models: [...preview.shared, ...preview.dependants],
      loaded: !!preview.loaded?.length,
    }),
  })
  if (!response.ok) throw new Error(await errorText(response))
  return response.json()
}

export const llamaModels = () => getJson<LlamaListing>('/llama/models', PAGE)

export const llamaFolder = (dir?: string) =>
  getJson<LlamaFolder>('/llama/files' + (dir ? '?' + new URLSearchParams({ dir }) : ''), PAGE)

export const addLlamaModel = (model: LocalLlamaModel) =>
  postJson<{ model: LlamaModel }>('/llama/models/add', model)

export const removeLlamaModel = (id: string) =>
  postJson<{ model: LlamaModel }>('/llama/models/remove', { id })

export const hfRepo = (repo: string) =>
  getJson<HfRepo>('/llama/hf?' + new URLSearchParams({ repo }), PAGE)

const llamaPullUrl = (id: string) => '/llama/pull?' + new URLSearchParams({ id })

export const currentLlamaPull = () => getJson<LlamaPull | null>('/llama/pull', PAGE)

export const llamaPullEvents = (id: string) => new EventSource(llamaPullUrl(id))

export const beginLlamaPull = (request: HfPullRequest) =>
  postJson<LlamaPull>('/llama/pull', request)

export async function cancelLlamaPull(id: string): Promise<void> {
  const response = await fetch(llamaPullUrl(id), { method: 'DELETE', headers: PAGE })
  if (!response.ok) throw new Error(await errorText(response))
}

export const setLlamaOptions = (id: string, options: LlamaRunOptions) =>
  postJson<{ model: LlamaModel }>('/llama/models/options', { id, ...options })

const pullUrl = (id: string) => '/flm/pull?' + new URLSearchParams({ id })

export const currentPull = () => getJson<ModelPull | null>('/flm/pull', PAGE)

export const pullEvents = (id: string) => new EventSource(pullUrl(id))

export async function beginPull(model: string): Promise<ModelPull> {
  const response = await fetch('/flm/pull', {
    method: 'POST',
    headers: { ...PAGE, 'Content-Type': 'application/json' },
    body: JSON.stringify({ model }),
  })
  if (!response.ok) throw new Error(await errorText(response))
  return response.json()
}

export async function cancelPull(id: string): Promise<void> {
  const response = await fetch(pullUrl(id), { method: 'DELETE', headers: PAGE })
  if (!response.ok) throw new Error(await errorText(response))
}

export interface ServeSettings {
  /** start flm serve with Nektar, when it isn't running */
  start: boolean
  /** the model to load at start; null: FLM loads one on the first chat */
  model: string | null
  /** --ctx-len; null: the model's own */
  ctx_len: number | null
  /** --pmode; null: FLM's default */
  power_mode: string | null
  extra_args: string
}

/** flm serve as Nektar sees it. Only the desktop app (or the server with --start-flm) starts it. */
export interface ServeStatus {
  available: boolean
  /** why Nektar can't start flm serve, when it can't */
  reason?: string
  settings: ServeSettings
  /** why the config file couldn't be read */
  settings_error: string | null
  /** where the output of an flm serve Nektar starts goes */
  log: string
  /** starting, running: Nektar started it; external: something else did */
  state?: 'starting' | 'running' | 'failed' | 'stopped' | 'external'
  /** it runs with the saved settings */
  applied?: boolean
  error?: string | null
  /** the installed models */
  models?: string[]
}

export const serveStatus = () => getJson<ServeStatus>('/flm/serve', PAGE)

async function postJson<T>(path: string, body: unknown): Promise<T> {
  const response = await fetch(path, {
    method: 'POST',
    headers: { ...PAGE, 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  })
  if (!response.ok) throw new Error(await errorText(response))
  return response.json()
}

export const saveServeSettings = (settings: ServeSettings) =>
  postJson<ServeStatus>('/flm/serve/settings', settings)

export const restartServe = () => postJson<ServeStatus>('/flm/serve/restart', {})

export interface LlamaServeSettings {
  /** start llama-server with Nektar */
  start: boolean
  /** the llama-server command; null: llama-server, on PATH or in ~/.local/bin */
  command: string | null
  /** where Nektar keeps its llama.cpp models; null: the default folder */
  models_dir: string | null
  /** a model unused this many minutes leaves memory; null: never */
  idle_minutes: number | null
  extra_args: string
  /** a llama-server started elsewhere, which Nektar uses as it is; read when Nektar starts */
  url: string | null
  /** ComfyUI on this machine, which llama.cpp's models share the GPU with */
  comfyui: string | null
  /** they hand the GPU over, one at a time; false: side by side, each keeping its models there */
  hand_over: boolean
}

/** llama-server as Nektar sees it. Only the desktop app (or the server with --start-llama)
 * starts it. */
export interface LlamaServeStatus {
  /** Nektar runs llama-server */
  available: boolean
  /** why Nektar doesn't, when it doesn't and none was started elsewhere */
  reason?: string
  /** where Nektar reaches it */
  url: string | null
  settings: LlamaServeSettings
  settings_error: string | null
  /** where the output of a llama-server Nektar starts goes */
  log: string
  models_dir: string
  default_models_dir: string
  /** the program the command names */
  command?: string
  /** why there is none */
  command_error?: string
  /** starting, running: Nektar started it; external: something else did */
  state?: 'starting' | 'running' | 'failed' | 'stopped' | 'external'
  /** it runs with the saved settings */
  applied?: boolean
  error?: string | null
}

export const llamaServeStatus = () => getJson<LlamaServeStatus>('/llama/serve', PAGE)

export const saveLlamaServeSettings = (settings: LlamaServeSettings) =>
  postJson<LlamaServeStatus>('/llama/serve/settings', settings)

export const restartLlamaServe = () => postJson<LlamaServeStatus>('/llama/serve/restart', {})

/** An OpenAI-compatible API elsewhere, as nektar's config file keeps it. Its key is kept
 * apart, and never comes back to the page. */
export interface RemoteSettings {
  /** its address, as its documentation gives it: https://api.openai.com/v1 */
  url: string | null
  /** the heading of its models; null: its host */
  name: string | null
  /** the models to offer; empty: all it lists that can chat */
  models: string[]
  /** the context of a model its list gives none for */
  context: number | null
  /** whether a model its list says nothing of reads pictures */
  pictures: boolean
}

export interface RemoteStatus {
  settings: RemoteSettings
  /** a key is saved */
  has_key: boolean
  /** the address NEKTAR_REMOTE_URL or --remote-url sets in place of the saved one */
  url_from_env: string | null
  /** NEKTAR_REMOTE_KEY sets the key in place of the saved one */
  key_from_env: boolean
  /** Nektar has a config file to save the settings in */
  can_save: boolean
  /** why the API isn't used or doesn't answer */
  error: string | null
  /** the API in use: its heading, and the models it offers */
  name?: string
  models?: string[]
}

export const remoteStatus = () => getJson<RemoteStatus>('/remote', PAGE)

/** Saves the settings; `key` left out keeps the saved key, null or '' takes it away. */
export const saveRemoteSettings = (settings: RemoteSettings & { key?: string | null }) =>
  postJson<RemoteStatus>('/remote/settings', settings)

export const profile = async () => (await getJson<{ turns: Turn[] }>('/profile')).turns

export const webStatus = () => getJson<{ search: boolean; engine?: string }>('/web/status', PAGE)

/** A streamed chat completion: yields each event until [DONE] or the end of the stream.
 * `aside`: a request on the side, such as a conversation's title, which the server doesn't
 * record as a turn. */
export async function* chat(
  body: ChatRequest,
  signal: AbortSignal,
  aside = false,
): AsyncGenerator<ChatChunk> {
  const r = await fetch('/v1/chat/completions', {
    method: 'POST',
    headers: {
      ...PAGE,
      'Content-Type': 'application/json',
      ...(aside ? { 'X-Nektar-Aside': '1' } : {}),
    },
    body: JSON.stringify(body),
    signal,
  })
  if (!r.ok || !r.body) throw new Error(await errorText(r))
  const reader = r.body.getReader()
  const dec = new TextDecoder()
  let buf = ''
  try {
    for (;;) {
      const { value, done } = await reader.read()
      buf += dec.decode(value ?? new Uint8Array(), { stream: !done })
      const frames = buf.split(/\r?\n\r?\n/)
      buf = frames.pop() ?? ''
      // an event's data lines joined by a newline, the optional space after "data:" dropped
      for (const f of frames) {
        const data = f
          .split(/\r?\n/)
          .filter((l) => l.startsWith('data:'))
          .map((l) => l.slice(l.startsWith('data: ') ? 6 : 5))
          .join('\n')
          .trim()
        if (!data) continue
        if (data === '[DONE]') return
        let chunk: ChatChunk
        try {
          chunk = JSON.parse(data) as ChatChunk
        } catch {
          continue // a line that is not JSON: skipped
        }
        if (chunk.error) throw new Error(chunk.error.message ?? 'the reply failed')
        yield chunk
      }
      if (done) return
    }
  } finally {
    reader.cancel().catch(() => {})
  }
}
