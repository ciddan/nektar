// llama.cpp's models, as Nektar registered them (/llama/), and downloads from Hugging Face.
import { getJson, postJson, request } from './http'
import type { Model } from './models-api'
import type {
  HfPullRequest,
  HfRepo,
  KvCache,
  LlamaFacts,
  LlamaFolder,
  LlamaPull,
  LlamaRole,
  LocalLlamaModel,
} from './server-types'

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

export const llamaModels = () => getJson<LlamaListing>('/llama/models')

export const llamaFolder = (dir?: string) =>
  getJson<LlamaFolder>('/llama/files' + (dir ? '?' + new URLSearchParams({ dir }) : ''))

export const addLlamaModel = (model: LocalLlamaModel) =>
  postJson<{ model: LlamaModel }>('/llama/models/add', model)

export const removeLlamaModel = (id: string) =>
  postJson<{ model: LlamaModel }>('/llama/models/remove', { id })

export const hfRepo = (repo: string) =>
  getJson<HfRepo>('/llama/hf?' + new URLSearchParams({ repo }))

/** Where a download is: its snapshots are streamed from there. */
export const llamaPullPath = (id: string) => '/llama/pull?' + new URLSearchParams({ id })

export const currentLlamaPull = () => getJson<LlamaPull | null>('/llama/pull')

export const beginLlamaPull = (pull: HfPullRequest) => postJson<LlamaPull>('/llama/pull', pull)

export async function cancelLlamaPull(id: string): Promise<void> {
  await request(llamaPullPath(id), { method: 'DELETE' })
}

export const setLlamaOptions = (id: string, options: LlamaRunOptions) =>
  postJson<{ model: LlamaModel }>('/llama/models/options', { id, ...options })
