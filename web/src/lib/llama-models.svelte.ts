// llama.cpp's models as Nektar registered them, for the Models view.
import * as api from './api'
import { refresh } from './engine.svelte'

export const llama = $state({
  data: null as api.LlamaListing | null,
  loading: false,
  error: '',
  /** adding or removing a model */
  working: false,
})

export async function loadLlama(): Promise<void> {
  llama.loading = true
  try {
    llama.data = await api.llamaModels()
    llama.error = ''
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
