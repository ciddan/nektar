// What the page asks its server about the models and what runs them, with the shapes of the
// answers. The requests themselves are http.ts's.

import type { Msg } from './convs.svelte'
import { followEvents, getJson, postJson, request, type Follower } from './http'
import type {
  ComfySaved,
  ContextUse,
  Health,
  KokoroServeSettings,
  KokoroServeStatus,
  LlamaPull,
  LlamaServeSettings,
  LlamaServeStatus,
  LoraPlaces,
  ModelPull,
  ReasoningCaps,
  RemoteSettings,
  RemoteStatus,
  RunPodAccount,
  RunPodRental,
  RunPodSettings,
  RunPodStatus,
  Runner,
  SandboxStatus,
  ServeSettings,
  ServeStatus,
  TelemetryStatus,
  Training,
  TrainingFile,
  TrainingFiles,
  TrainingPace,
} from './server-types'

/** What the server says of itself and of what it runs, in the server's own types
 * (server-types.ts, written from them). A runner is FastFlowLM on the NPU, llama.cpp, or an
 * OpenAI-compatible API elsewhere, whose key is kept apart from its settings and never comes
 * back to the page. */
export type {
  Health,
  KokoroServeSettings,
  KokoroServeStatus,
  LlamaPull,
  LlamaServeSettings,
  LlamaServeStatus,
  ModelPull,
  RemoteSettings,
  RemoteStatus,
  RunPodAccount,
  RunPodRental,
  RunPodSettings,
  RunPodStatus,
  Runner,
  SandboxStatus,
  ServeSettings,
  ServeStatus,
  Training,
  TrainingPace,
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
  /** what it can do about reasoning, as Nektar worked it out (reasoning.rs) */
  reasoning?: ReasoningCaps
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
  /** it holds its own multi-token-prediction head, which drafts with no draft model */
  drafter?: boolean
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
  /** none in a turn kept from before there were memories */
  memories?: number
  tools: number
  skills: number
  messages: number
  files: number
  results: number
}

export const health = () => getJson<Health>('/health')

/** How full a conversation leaves a model's context, as a turn in it would count it; `prompt`:
 * its system prompt, by id. */
export const contextUse = (conversation: string, model: string, prompt: string | null) =>
  getJson<ContextUse>(
    '/turns/context?' +
      new URLSearchParams(prompt ? { conversation, model, prompt } : { conversation, model }),
  )

export const models = async () => (await getJson<{ data: Model[] }>('/v1/models')).data ?? []

export const modelLibrary = (fresh = false) =>
  getJson<ModelLibrary>(fresh ? '/flm/models?refresh=1' : '/flm/models')

export const removalPreview = (model: string) =>
  getJson<ModelRemoval>('/flm/remove?' + new URLSearchParams({ model }))

export const removeModel = (model: string, preview: ModelRemoval) =>
  postJson<{ affected: string[] }>('/flm/remove', {
    model,
    affected_models: [...preview.shared, ...preview.dependants],
    loaded: !!preview.loaded?.length,
  })

export const llamaModels = () => getJson<LlamaListing>('/llama/models')

export const llamaFolder = (dir?: string) =>
  getJson<LlamaFolder>('/llama/files' + (dir ? '?' + new URLSearchParams({ dir }) : ''))

export const addLlamaModel = (model: LocalLlamaModel) =>
  postJson<{ model: LlamaModel }>('/llama/models/add', model)

export const removeLlamaModel = (id: string) =>
  postJson<{ model: LlamaModel }>('/llama/models/remove', { id })

export const hfRepo = (repo: string) =>
  getJson<HfRepo>('/llama/hf?' + new URLSearchParams({ repo }))

const llamaPullUrl = (id: string) => '/llama/pull?' + new URLSearchParams({ id })

export const currentLlamaPull = () => getJson<LlamaPull | null>('/llama/pull')

/** Follows a download's snapshots, until `signal` aborts. */
export const followLlamaPull = (id: string, signal: AbortSignal, follower: Follower<LlamaPull>) =>
  followEvents(llamaPullUrl(id), signal, follower)

export const beginLlamaPull = (pull: HfPullRequest) => postJson<LlamaPull>('/llama/pull', pull)

export async function cancelLlamaPull(id: string): Promise<void> {
  await request(llamaPullUrl(id), { method: 'DELETE' })
}

export const setLlamaOptions = (id: string, options: LlamaRunOptions) =>
  postJson<{ model: LlamaModel }>('/llama/models/options', { id, ...options })

// ---- each model's sampling settings (/models/sampling)

/** A model's sampling settings; one left out keeps its runner's default. */
export interface Sampling {
  temperature?: number
  top_k?: number
  top_p?: number
  min_p?: number
  repetition_penalty?: number
}

export interface SamplingListing {
  /** by model id: only the models that have settings */
  models: Record<string, Sampling>
}

export const modelSampling = () => getJson<SamplingListing>('/models/sampling')

/** Sets a model's settings: those left out or null are unset. */
export const saveModelSampling = (model: string, sampling: Record<keyof Sampling, number | null>) =>
  postJson<SamplingListing>('/models/sampling', { model, ...sampling })

const pullUrl = (id: string) => '/flm/pull?' + new URLSearchParams({ id })

export const currentPull = () => getJson<ModelPull | null>('/flm/pull')

/** Follows a download's snapshots, until `signal` aborts. */
export const followPull = (id: string, signal: AbortSignal, follower: Follower<ModelPull>) =>
  followEvents(pullUrl(id), signal, follower)

export const beginPull = (model: string) => postJson<ModelPull>('/flm/pull', { model })

export async function cancelPull(id: string): Promise<void> {
  await request(pullUrl(id), { method: 'DELETE' })
}

export const serveStatus = () => getJson<ServeStatus>('/flm/serve')

export const saveServeSettings = (settings: ServeSettings) =>
  postJson<ServeStatus>('/flm/serve/settings', settings)

export const restartServe = () => postJson<ServeStatus>('/flm/serve/restart', {})

export const llamaServeStatus = () => getJson<LlamaServeStatus>('/llama/serve')

export const saveLlamaServeSettings = (settings: LlamaServeSettings) =>
  postJson<LlamaServeStatus>('/llama/serve/settings', settings)

export const restartLlamaServe = () => postJson<LlamaServeStatus>('/llama/serve/restart', {})

export const kokoroServeStatus = () => getJson<KokoroServeStatus>('/kokoro/serve')

export const saveKokoroServeSettings = (settings: KokoroServeSettings) =>
  postJson<KokoroServeStatus>('/kokoro/serve/settings', settings)

export const restartKokoroServe = () => postJson<KokoroServeStatus>('/kokoro/serve/restart', {})

/** Kokoro's voices, and the one a request without a voice gets. */
export interface Voices {
  voices: { id: string; default: boolean }[]
  default: string
}

export const speechVoices = () => getJson<Voices>('/v1/audio/voices')

/** `text` said in `voice` at `speed`, as a WAV file. */
export const speak = async (text: string, voice: string, speed: number): Promise<Blob> =>
  (
    await request('/v1/audio/speech', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ input: text, voice, speed, response_format: 'wav' }),
    })
  ).blob()

/** `text` said in Settings → Speech's voice, raw 16-bit mono PCM at 24 kHz, as it's made. */
export const speakStream = (text: string, signal: AbortSignal): Promise<Response> =>
  request('/v1/audio/speech', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ input: text, response_format: 'pcm' }),
    signal,
  })

/** A reply's audio as it's read while it's written, from its speech session. */
export const speechSession = (id: string, signal: AbortSignal): Promise<Response> =>
  request(`/v1/audio/speech/${encodeURIComponent(id)}`, { signal })

export const remoteStatus = () => getJson<RemoteStatus>('/remote')

/** Telemetry as the server started with it: set in its config file, shown here. */
export const telemetryStatus = () => getJson<TelemetryStatus>('/telemetry')

/** Saves the settings; `key` left out keeps the saved key, null or '' takes it away. */
export const saveRemoteSettings = (settings: RemoteSettings & { key?: string | null }) =>
  postJson<RemoteStatus>('/remote/settings', settings)

export const runpodStatus = () => getJson<RunPodStatus>('/runpod')

/** What RunPod says of the account, asked of it now. */
export const runpodAccount = () => getJson<RunPodAccount>('/runpod/account')

/** Saves the settings; `key` left out keeps the saved key, null or '' takes it away. */
export const saveRunPodSettings = (settings: RunPodSettings & { key?: string | null }) =>
  postJson<RunPodStatus>('/runpod/settings', settings)

/** The GPU rented now, or the last one; null when none ever was. */
export const runpodRental = () => getJson<RunPodRental | null>('/runpod/pods')

/** Ends a rental, and its pod once what was trained on it is here, or without it. */
export const endRunPodRental = (id: string, without_files: boolean) =>
  postJson<RunPodRental | null>(`/runpod/pods/${encodeURIComponent(id)}/end`, { without_files })

/** Has a stopped pod started again for what is on it; `cap_usd`: what it may cost in all. */
export const fetchFromRunPod = (id: string, cap_usd?: number) =>
  postJson<RunPodRental | null>(`/runpod/pods/${encodeURIComponent(id)}/fetch`, { cap_usd })

/** Lets the pod cost more. */
export const raiseRunPodCap = (id: string, cap_usd: number) =>
  postJson<RunPodRental | null>(`/runpod/pods/${encodeURIComponent(id)}/cap`, { cap_usd })

/** The latest trainings, the newest first; with `ask`, those one call in a chat asked for. */
export const trainings = (ask?: string) =>
  getJson<Training[]>(ask ? `/trainings?ask=${encodeURIComponent(ask)}` : '/trainings')

/** How long trainings have taken, on each GPU that has trained any. */
export const trainingPaces = () => getJson<TrainingPace[]>('/trainings/paces')

/** The GPUs a pod may be rented with, at their prices now at most, and what it may cost. */
export interface PodApproval {
  gpus: { id: string; price: number }[]
  cap_usd: number
}

/** Approves the trainings a chat asked for: with a pod rented for them, or for the pod there is,
 * with a higher cap if one is given. */
export const approveTrainings = (ask: string, how: { rent: PodApproval } | { cap_usd?: number }) =>
  postJson<Training[]>(`/trainings/asks/${encodeURIComponent(ask)}/approve`, how)

export const rejectTrainings = (ask: string) =>
  postJson<Training[]>(`/trainings/asks/${encodeURIComponent(ask)}/reject`, {})

export interface ArrivedNote {
  conversation: string
  note: Msg
  /** the model's answer to it, which turn `turn` writes */
  reply?: Msg
  turn?: string
}

/** The notes of trainings put in chats since `after`; none with 0, which asks where to begin.
 * `missed`: others came that the server no longer lists. */
export const trainingNotes = (after: number) =>
  getJson<{ notes: ArrivedNote[]; after: number; missed: boolean }>(
    `/trainings/notes?after=${after}`,
  )

/** Stops a training, or takes it from the queue. */
export const stopTraining = (id: string) =>
  postJson<Training[]>(`/trainings/${encodeURIComponent(id)}/stop`, {})

/** What a training made that is here. */
export const trainingFiles = (id: string) =>
  getJson<TrainingFiles>(`/trainings/${encodeURIComponent(id)}/files`)

/** Where one of its files is; with `?save=true`, to save it. */
export const trainingFilePath = (id: string, run: number, name: string) =>
  `/trainings/${encodeURIComponent(id)}/files/${run}/${encodeURIComponent(name)}`

export const deleteTrainingFiles = (id: string, files: TrainingFile[]) =>
  postJson<Training[]>(`/trainings/${encodeURIComponent(id)}/files/delete`, {
    files: files.map(({ run, name }) => ({ run, name })),
  })

/** Where in ComfyUI a trained LoRA can be put. */
export const loraPlaces = () => getJson<LoraPlaces>('/trainings/comfyui')

interface PickedFile {
  run: number
  name: string
}

/** Puts a checkpoint into ComfyUI, as `as`, with one of the training's samples as its preview. */
export const saveToComfy = (
  id: string,
  how: PickedFile & { as: string; root: string; folder: string; preview: PickedFile | null },
) => postJson<ComfySaved>(`/trainings/${encodeURIComponent(id)}/comfyui`, how)

/** Gives a checkpoint that is in ComfyUI another preview. */
export const changeComfyPreview = (id: string, how: PickedFile & { preview: PickedFile }) =>
  postJson<void>(`/trainings/${encodeURIComponent(id)}/comfyui/preview`, how)

export const profile = async () => (await getJson<{ turns: Turn[] }>('/profile')).turns

export const webStatus = () => getJson<{ search: boolean; engine?: string }>('/web/status')

/** Where the chat's web searches go (web-providers.svelte.ts). */
export interface WebProviders {
  /** null when Nektar wasn't given a SearXNG address */
  searxng: {
    address: string
    answers: boolean
    /** its engines for a general search: whether it's on, whether SearXNG has it on itself, which
     * it is unless Settings turned it, and whether only a search naming it asks it, when on */
    engines: { name: string; on: boolean; default: boolean; named: boolean }[]
    /** its image engines Settings lists, under their groups: whether it's on, whether
     * it would be if Settings hadn't turned it (Nektar's default, else SearXNG's), and whether
     * only a search naming it asks it, when on */
    imageEngines: { name: string; group: string; on: boolean; default: boolean; named: boolean }[]
  } | null
  /** asked directly when SearXNG doesn't answer; `paused`: seconds left after its bot check */
  duckduckgo: { on: boolean; paused: number | null }
  /** where a search goes now; null: nowhere, as nothing that answers is on */
  using: 'searxng' | 'duckduckgo' | null
  /** what Settings turned off: `duckduckgo`, and SearXNG's engines as `searxng/<name>` */
  off: string[]
  /** SearXNG's engines Settings turned on, as `searxng/<name>` */
  on: string[]
  /** SearXNG's engines only a search naming them asks, as `searxng/<name>` */
  named: string[]
  /** the last search since Nektar started: results by engine, and engines that didn't answer */
  last: {
    provider: 'searxng' | 'duckduckgo'
    at: number
    engines: Record<string, number>
    unresponsive: { name: string; reason: string }[]
  } | null
}

export const webProviders = () => getJson<WebProviders>('/web/providers')

export const saveWebProviders = (choices: Pick<WebProviders, 'off' | 'on' | 'named'>) =>
  postJson<WebProviders>('/web/providers', choices)

export const sandboxStatus = () => getJson<SandboxStatus>('/sandbox')

export const buildSandbox = () => postJson<SandboxStatus>('/sandbox/build', {})
