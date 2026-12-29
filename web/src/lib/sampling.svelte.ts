// Each model's sampling settings, as Settings sets them. The server keeps them and puts them
// into every request for that model, whatever runs it.
import * as modelsApi from './models-api'
import type { Sampling } from './server-types'

export const sampling = $state({
  /** by model id: only the models that have settings */
  models: {} as Record<string, Sampling>,
  /** the server has answered */
  loaded: false,
})

export async function loadSampling() {
  try {
    sampling.models = (await modelsApi.modelSampling()).models
    sampling.loaded = true
  } catch {
    // Settings shows the model's fields once the server answers
  }
}

/** Saves a model's settings; empty ones (null) keep the runner's default. */
export async function saveSampling(model: string, values: Record<keyof Sampling, number | null>) {
  sampling.models = (await modelsApi.saveModelSampling(model, values)).models
}
