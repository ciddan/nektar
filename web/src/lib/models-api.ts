// The models the runners list, with the server's health: what the model menu shows, how much of a
// model's context a chat fills, and each model's sampling settings.
import { getJson, postJson } from './http'
import type { ContextUse, Health, ReasoningCaps, Runner, Sampling } from './server-types'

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

export const health = () => getJson<Health>('/health')

/** How full a conversation leaves a model's context, as a turn in it would count it; `prompt`:
 * its system prompt, by id. */
export const contextUse = (conversation: string, model: string, prompt: string | null) =>
  getJson<ContextUse>(
    '/turns/context?' +
      new URLSearchParams(prompt ? { conversation, model, prompt } : { conversation, model }),
  )

export const models = async () => (await getJson<{ data: Model[] }>('/v1/models')).data ?? []

export interface SamplingListing {
  /** by model id: only the models that have settings */
  models: Record<string, Sampling>
}

export const modelSampling = () => getJson<SamplingListing>('/models/sampling')

/** Sets a model's settings: those left out or null are unset. */
export const saveModelSampling = (model: string, sampling: Record<keyof Sampling, number | null>) =>
  postJson<SamplingListing>('/models/sampling', { model, ...sampling })
