// llama.cpp's llama-server as the desktop app runs it: the settings it starts with, and
// whether it runs. A change to them starts it again, so the Models view's list may change too.
import * as serversApi from './servers-api'
import type { LlamaServeStatus } from './server-types'
import { refresh } from './engine.svelte'
import { loadLlama } from './llama-models.svelte'
import { serveStateText } from './runners'
import { serveStore } from './serve-store'

export const llamaServe = $state({
  /** null until the server answers, or when it doesn't */
  status: null as LlamaServeStatus | null,
  /** a save, start or restart is under way */
  busy: false,
  /** why the last save or restart failed */
  error: '',
})

/** Whether Settings has a llama.cpp card: for a llama-server Nektar can run, or one it uses as
 * it is. */
export const hasLlamaCard = (): boolean =>
  !!llamaServe.status && (llamaServe.status.available || llamaServe.status.state === 'external')

/** Where llama-server stands, in words. */
export function llamaText(): string {
  const router = llamaServe.status
  if (llamaServe.busy) return 'Applying…'
  if (router?.state === 'external' && !router.available) return 'Started outside Nektar'
  return serveStateText(router?.state)
}

const server = serveStore<LlamaServeStatus>(llamaServe, {
  read: serversApi.llamaServeStatus,
  send: serversApi.saveLlamaServeSettings,
  busy: (on) => (llamaServe.busy = on),
  savesApply: true,
  // the page needn't wait for its next check of the engine and the models to see them
  changed() {
    void refresh(true)
    void loadLlama()
  },
})

export const loadLlamaServe = server.load

/** Saves a change to the settings. Nektar starts llama-server again to apply it, once no reply
 * is in flight. */
export const saveLlamaServe = server.save

/** Starts llama-server again with the saved settings, or starts it. */
export const restartLlamaServe = () => server.apply(serversApi.restartLlamaServe)
