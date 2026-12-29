// The servers Nektar runs, or uses where they are: flm serve, llama-server and Kokoro, with the
// settings each starts with, and the remote API, an OpenAI-compatible one elsewhere, whose key is
// kept apart from its settings and never comes back to the page.
import { getJson, postJson, sendJson } from './http'
import type {
  KokoroServeSettings,
  KokoroServeStatus,
  LlamaServeSettings,
  LlamaServeStatus,
  RemoteSettings,
  RemoteStatus,
  ServeSettings,
  ServeStatus,
} from './server-types'

/** Saves the settings of a server; the page may be closed meanwhile. */
const save = <T>(path: string, settings: object) =>
  sendJson<T>(path, 'POST', settings, { keepalive: true })

export const serveStatus = () => getJson<ServeStatus>('/flm/serve')

export const saveServeSettings = (settings: ServeSettings) =>
  save<ServeStatus>('/flm/serve/settings', settings)

export const restartServe = () => postJson<ServeStatus>('/flm/serve/restart', {})

export const llamaServeStatus = () => getJson<LlamaServeStatus>('/llama/serve')

export const saveLlamaServeSettings = (settings: LlamaServeSettings) =>
  save<LlamaServeStatus>('/llama/serve/settings', settings)

export const restartLlamaServe = () => postJson<LlamaServeStatus>('/llama/serve/restart', {})

export const kokoroServeStatus = () => getJson<KokoroServeStatus>('/kokoro/serve')

export const saveKokoroServeSettings = (settings: KokoroServeSettings) =>
  save<KokoroServeStatus>('/kokoro/serve/settings', settings)

export const restartKokoroServe = () => postJson<KokoroServeStatus>('/kokoro/serve/restart', {})

export const remoteStatus = () => getJson<RemoteStatus>('/remote')

/** Saves the settings; `key` left out keeps the saved key, null or '' takes it away. */
export const saveRemoteSettings = (settings: RemoteSettings & { key?: string | null }) =>
  postJson<RemoteStatus>('/remote/settings', settings)
