// llama.cpp's llama-server as the desktop app runs it: the settings it starts with, and
// whether it runs. A change to them starts it again, so the Models view's list may change too.
import * as api from './api'
import { refresh } from './engine.svelte'
import { loadLlama } from './llama-models.svelte'
import { serveStateText } from './runners'
import { errorMessage } from './util'

export const llamaServe = $state({
  /** null until the server answers, or when it doesn't */
  status: null as api.LlamaServeStatus | null,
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

let checking: ReturnType<typeof setTimeout> | null = null

export async function loadLlamaServe() {
  try {
    llamaServe.status = await api.llamaServeStatus()
  } catch {
    llamaServe.status = null
    return
  }
  followStart()
}

/** While llama-server starts, checks on it every second; once it's up (or down), checks the
 * engine and the models, so the page needn't wait for its next check to see them. */
function followStart() {
  if (checking || llamaServe.status?.state !== 'starting') return
  checking = setTimeout(async () => {
    checking = null
    await loadLlamaServe()
    if (llamaServe.status?.state !== 'starting') afterStart()
  }, 1000)
}

function afterStart() {
  void refresh(true)
  void loadLlama()
}

/** Runs a save or a restart, which may start llama-server again. */
async function apply(change: () => Promise<api.LlamaServeStatus>) {
  llamaServe.busy = true
  try {
    llamaServe.status = await change()
    llamaServe.error = ''
  } catch (e) {
    llamaServe.error = errorMessage(e)
    await loadLlamaServe()
  } finally {
    llamaServe.busy = false
  }
  afterStart()
  followStart()
}

/** Saves a change to the settings. Nektar starts llama-server again to apply it, once no reply
 * is in flight. */
export async function saveLlamaServe(change: Partial<api.LlamaServeSettings>) {
  const status = llamaServe.status
  if (!status) return
  await apply(() => api.saveLlamaServeSettings({ ...status.settings, ...change }))
}

/** Starts llama-server again with the saved settings, or starts it. */
export async function restartLlamaServe() {
  await apply(api.restartLlamaServe)
}
