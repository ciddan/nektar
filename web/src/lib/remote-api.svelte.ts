// An OpenAI-compatible API elsewhere, as Settings sets it up: its address, its key, and which
// of its models to offer. Saving uses it at once, so the model menu is checked again after.
import * as api from './api'
import { refresh } from './engine.svelte'

export const remoteApi = $state({
  /** null until the server answers, or when it doesn't */
  status: null as api.RemoteStatus | null,
  /** a save is under way */
  busy: false,
  /** why the last save failed */
  error: '',
})

export async function loadRemote() {
  try {
    remoteApi.status = await api.remoteStatus()
  } catch {
    remoteApi.status = null
  }
}

/** Saves a change to the settings. `key`: a new key; null takes the saved one away; left out,
 * the saved one stays. */
export async function saveRemote(change: Partial<api.RemoteSettings>, key?: string | null) {
  const status = remoteApi.status
  if (!status) return
  remoteApi.busy = true
  try {
    const settings = { ...status.settings, ...change }
    remoteApi.status = await api.saveRemoteSettings(
      key === undefined ? settings : { ...settings, key },
    )
    remoteApi.error = ''
  } catch (e) {
    remoteApi.error = e instanceof Error ? e.message : String(e)
    await loadRemote()
  } finally {
    remoteApi.busy = false
  }
  await refresh(true)
}
