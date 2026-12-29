// FastFlowLM's models (/flm/): its library, removing one, and downloads.
import { getJson, postJson, request } from './http'
import type { ModelPull, ModelRemoval } from './server-types'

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

/** Where a download is: its snapshots are streamed from there. */
export const pullPath = (id: string) => '/flm/pull?' + new URLSearchParams({ id })

export const currentPull = () => getJson<ModelPull | null>('/flm/pull')

export const beginPull = (model: string) => postJson<ModelPull>('/flm/pull', { model })

export async function cancelPull(id: string): Promise<void> {
  await request(pullPath(id), { method: 'DELETE' })
}
