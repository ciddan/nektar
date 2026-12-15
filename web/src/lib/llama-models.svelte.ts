// llama.cpp's models as Nektar registered them, for the Models view, and downloads of them from
// Hugging Face, which belong to the server: the page follows one, and picks it up again when it
// comes back.
import * as api from './api'
import { refresh } from './engine.svelte'

export const llama = $state({
  data: null as api.LlamaListing | null,
  loading: false,
  error: '',
  /** adding, removing or setting a model's options */
  working: false,
  /** the last download from Hugging Face */
  pull: null as api.LlamaPull | null,
  pullError: '',
})

export const isPulling = (pull: api.LlamaPull | null) =>
  pull?.phase === 'downloading' || pull?.phase === 'verifying' || pull?.phase === 'cancelling'

export const pullPercent = (pull: api.LlamaPull) =>
  pull.bytes_total ? Math.min(100, Math.floor((100 * pull.bytes_done) / pull.bytes_total)) : null

export async function loadLlama(): Promise<void> {
  llama.loading = true
  try {
    const data = await api.llamaModels()
    llama.data = data
    llama.error = ''
    // a download started elsewhere, or before the page was reloaded
    if (data.pull && data.pull.id !== llama.pull?.id) follow(data.pull)
  } catch (e) {
    llama.error = e instanceof Error ? e.message : String(e)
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

export const addModel = (model: api.LocalLlamaModel) => change(() => api.addLlamaModel(model))

export const removeModel = (id: string) => change(() => api.removeLlamaModel(id))

/** Saves a model's run options; llama-server reads them at once. Answers the model as saved. */
export const setOptions = (id: string, options: api.LlamaRunOptions) =>
  change(() => api.setLlamaOptions(id, options)).then((r) => r.model)

/** the download being followed: aborted to stop following it */
let following: AbortController | null = null

/** Shows a download, and follows it until it ends; then reads the models again. */
function follow(pull: api.LlamaPull) {
  following?.abort()
  following = null
  llama.pull = pull
  if (!isPulling(pull)) return
  const controller = new AbortController()
  following = controller
  void api.followLlamaPull(pull.id, controller.signal, {
    event(next) {
      llama.pull = next
      if (isPulling(next)) return
      controller.abort()
      following = null
      void Promise.all([loadLlama(), refresh(true)])
    },
    async dropped() {
      // the server went away a moment, or the download did
      const current = await api.currentLlamaPull().catch(() => undefined)
      if (following !== controller || current === undefined) return
      if (!current || current.id !== pull.id || !isPulling(current)) {
        controller.abort()
        following = null
        llama.pull = current
        void loadLlama()
      }
    },
  })
}

/** Starts downloading a model from Hugging Face. */
export async function download(request: api.HfPullRequest): Promise<void> {
  llama.pullError = ''
  follow(await api.beginLlamaPull(request))
}

export async function stopDownload(id: string): Promise<void> {
  llama.pullError = ''
  try {
    await api.cancelLlamaPull(id)
  } catch (e) {
    llama.pullError = e instanceof Error ? e.message : String(e)
  }
}
