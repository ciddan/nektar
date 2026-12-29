// llama.cpp's models as Nektar registered them, for the Models view, and downloads of them from
// Hugging Face, which belong to the server: the page follows one, and picks it up again when it
// comes back.
import * as llamaApi from './llama-models-api'
import type { LlamaListing, LlamaRunOptions } from './llama-models-api'
import type { HfPullRequest, LlamaPull, LocalLlamaModel } from './server-types'
import { refresh } from './engine.svelte'
import { pullFollower } from './pulls'
import { errorMessage } from './util'

export const llama = $state({
  data: null as LlamaListing | null,
  loading: false,
  error: '',
  /** adding, removing or setting a model's options */
  working: false,
  /** the last download from Hugging Face */
  pull: null as LlamaPull | null,
  pullError: '',
})

export async function loadLlama(): Promise<void> {
  llama.loading = true
  try {
    const data = await llamaApi.llamaModels()
    llama.data = data
    llama.error = ''
    // a download started elsewhere, or before the page was reloaded
    if (data.pull && data.pull.id !== llama.pull?.id) void follow(data.pull)
  } catch (e) {
    llama.error = errorMessage(e)
  } finally {
    llama.loading = false
  }
}

/** Runs a change, then reads the registry and the engine's model list again. */
async function change<T>(action: () => Promise<T>): Promise<T> {
  llama.working = true
  try {
    return await action()
  } finally {
    llama.working = false
    await Promise.all([loadLlama(), refresh(true)])
  }
}

export const addModel = (model: LocalLlamaModel) => change(() => llamaApi.addLlamaModel(model))

export const removeModel = (id: string) => change(() => llamaApi.removeLlamaModel(id))

/** Saves a model's run options; llama-server reads them at once. Answers the model as saved. */
export const setOptions = (id: string, options: LlamaRunOptions) =>
  change(() => llamaApi.setLlamaOptions(id, options)).then((r) => r.model)

/** Shows a download, and follows it until it ends; then reads the models again. */
const follow = pullFollower<LlamaPull>({
  path: llamaApi.llamaPullPath,
  current: llamaApi.currentLlamaPull,
  show: (pull) => (llama.pull = pull),
  over: () => void Promise.all([loadLlama(), refresh(true)]),
  gone() {
    llama.pull = null
    void loadLlama()
  },
})

/** Starts downloading a model from Hugging Face. */
export async function download(request: HfPullRequest): Promise<void> {
  llama.pullError = ''
  void follow(await llamaApi.beginLlamaPull(request))
}

export async function stopDownload(id: string): Promise<void> {
  llama.pullError = ''
  try {
    await llamaApi.cancelLlamaPull(id)
  } catch (e) {
    llama.pullError = errorMessage(e)
  }
}
