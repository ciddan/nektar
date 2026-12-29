// What the page knows about the engine: whether a model runner answers (FastFlowLM's, llama.cpp's
// or a remote API), their models, the server's health.
import * as modelsApi from './models-api'
import * as webApi from './web-api'
import type { Model } from './models-api'
import type { Health, Runner } from './server-types'
import { settings } from './settings.svelte'
import { pretty, errorMessage } from './util'

export const engine = $state({
  online: false,
  health: null as Health | null,
  models: [] as Model[],
  webOk: false,
  error: '',
})

/** What the page says while `engine.online` is false: none of the runners answers, or Nektar's
 * own server doesn't. */
export const NO_RUNNER = 'No model runner is answering'

/** The chosen model's catalog entry, if it is still listed. */
export const chosen = () => engine.models.find((m) => m.id === settings.model) ?? null

/** What the page calls a model: the name llama.cpp's was registered under, else its id made
 * readable. */
export function modelName(id: string): string {
  return engine.models.find((m) => m.id === id)?.name ?? pretty(id)
}

/** The runner a listed model is on, which the top bar's chip shows by its colour. */
export const modelRunner = (id: string): Runner | null => {
  const model = engine.models.find((m) => m.id === id)
  return model ? (model.runner ?? 'flm') : null
}

export const readsImages = () => !!chosen()?.input_modalities?.includes('image')

let running: Promise<void> | null = null

/** One refresh at a time: a slow engine must not pile up requests. Online needs both /health
 * and /v1/models to answer. */
export function refresh(afterCurrent = false): Promise<void> {
  if (afterCurrent && running) return running.then(() => refresh())
  running ??= (async () => {
    try {
      const [h, m] = await Promise.all([modelsApi.health(), modelsApi.models()])
      engine.health = h
      engine.models = m.filter(
        (model) => !model.capabilities || model.capabilities.includes('completion'),
      )
      engine.online = true
      engine.error = ''
    } catch (e) {
      engine.online = false
      engine.health = null
      engine.error = errorMessage(e)
    }
    if (engine.online) {
      if (settings.model && !engine.models.some((m) => m.id === settings.model))
        settings.model = null
      if (!settings.model && engine.models.length === 1) settings.model = engine.models[0]!.id
    }
    try {
      engine.webOk = (await webApi.webStatus()).search
    } catch {
      engine.webOk = false
    }
  })().finally(() => {
    running = null
  })
  return running
}
