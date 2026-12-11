// Every call the page makes to its backend goes through here, so the transport can change
// (today HTTP to nektar's Python server; later Tauri's core) without touching the views.

import type {
  ContextUse,
  Health,
  LlamaPull,
  LlamaServeSettings,
  LlamaServeStatus,
  ModelPull,
  RemoteSettings,
  RemoteStatus,
  Runner,
  SandboxStatus,
  ServeSettings,
  ServeStatus,
} from './server-types'

/** What the server says of itself and of what it runs, in the server's own types
 * (server-types.ts, written from them). A runner is FastFlowLM on the NPU, llama.cpp, or an
 * OpenAI-compatible API elsewhere, whose key is kept apart from its settings and never comes
 * back to the page. */
export type {
  Health,
  LlamaPull,
  LlamaServeSettings,
  LlamaServeStatus,
  ModelPull,
  RemoteSettings,
  RemoteStatus,
  Runner,
  SandboxStatus,
  ServeSettings,
  ServeStatus,
} from './server-types'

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

export interface ModelRemoval {
  disk_bytes: number | null
  shared: string[]
  dependants: string[]
  loaded: string[] | null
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
  /** what the prompt was made of: the server's guess at each part's tokens (prompt_parts.rs) */
  parts?: PromptParts | null
  /** a llama.cpp model's tokenizer counted the parts, rather than the server guessing them */
  parts_counted?: boolean
  /** with parts counted: how many pictures the prompt had, which the tokenizer doesn't count */
  pictures?: number
  /** with pictures counted: the prompt counted again without them, template and all */
  text_tokens?: number
}

export interface PromptParts {
  system: number
  tools: number
  skills: number
  messages: number
  files: number
  results: number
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

/** How full a conversation leaves a model's context, as a turn in it would count it; `prompt`:
 * its system prompt, by id. */
export const contextUse = (conversation: string, model: string, prompt: string | null) =>
  getJson<ContextUse>(
    '/turns/context?' +
      new URLSearchParams(prompt ? { conversation, model, prompt } : { conversation, model }),
    PAGE,
  )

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

export const llamaServeStatus = () => getJson<LlamaServeStatus>('/llama/serve', PAGE)

export const saveLlamaServeSettings = (settings: LlamaServeSettings) =>
  postJson<LlamaServeStatus>('/llama/serve/settings', settings)

export const restartLlamaServe = () => postJson<LlamaServeStatus>('/llama/serve/restart', {})

export const remoteStatus = () => getJson<RemoteStatus>('/remote', PAGE)

/** Saves the settings; `key` left out keeps the saved key, null or '' takes it away. */
export const saveRemoteSettings = (settings: RemoteSettings & { key?: string | null }) =>
  postJson<RemoteStatus>('/remote/settings', settings)

export const profile = async () => (await getJson<{ turns: Turn[] }>('/profile')).turns

export const webStatus = () => getJson<{ search: boolean; engine?: string }>('/web/status', PAGE)

/** Where the chat's web searches go (web-providers.svelte.ts). */
export interface WebProviders {
  /** null when Nektar wasn't given a SearXNG address */
  searxng: {
    address: string
    answers: boolean
    /** its engines for a general search: whether a search asks it, and whether SearXNG has it
     * on itself, which it is unless Settings turned it */
    engines: { name: string; on: boolean; default: boolean }[]
  } | null
  /** asked directly when SearXNG doesn't answer; `paused`: seconds left after its bot check */
  duckduckgo: { on: boolean; paused: number | null }
  /** where a search goes now; null: nowhere, as nothing that answers is on */
  using: 'searxng' | 'duckduckgo' | null
  /** what Settings turned off: `duckduckgo`, and SearXNG's engines as `searxng/<name>` */
  off: string[]
  /** SearXNG's engines Settings turned on, as `searxng/<name>` */
  on: string[]
  /** the last search since Nektar started: results by engine, and engines that didn't answer */
  last: {
    provider: 'searxng' | 'duckduckgo'
    at: number
    engines: Record<string, number>
    unresponsive: { name: string; reason: string }[]
  } | null
}

export const webProviders = () => getJson<WebProviders>('/web/providers', PAGE)

export const saveWebProviders = (choices: { off: string[]; on: string[] }) =>
  postJson<WebProviders>('/web/providers', choices)

export const sandboxStatus = () => getJson<SandboxStatus>('/sandbox', PAGE)

export const buildSandbox = () => postJson<SandboxStatus>('/sandbox/build', {})
