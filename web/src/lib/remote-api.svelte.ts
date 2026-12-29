// An OpenAI-compatible API elsewhere, as Settings sets it up: its address, its key, and which
// of its models to offer. Saving uses it at once, so the model menu is checked again after.
import * as serversApi from './servers-api'
import type { RemoteSettings, RemoteStatus } from './server-types'
import { refresh } from './engine.svelte'
import { errorMessage } from './util'

export const remoteApi = $state({
  /** null until the server answers, or when it doesn't */
  status: null as RemoteStatus | null,
  /** a save is under way */
  busy: false,
  /** why the last save failed */
  error: '',
})

export async function loadRemote() {
  try {
    remoteApi.status = await serversApi.remoteStatus()
  } catch {
    remoteApi.status = null
  }
}

/** Whether the API is set up and answers, in words. */
export function remoteText(): string {
  const remote = remoteApi.status
  if (remoteApi.busy) return 'Checking…'
  if (!remote?.name) return 'Not set up'
  if (remote.error) return `${remote.name} doesn't answer`
  const count = remote.models?.length ?? 0
  return `${remote.name} answers · ${count} ${count === 1 ? 'model' : 'models'}`
}

/** Saves a change to the settings. `key`: a new key; null takes the saved one away; left out,
 * the saved one stays. */
export async function saveRemote(change: Partial<RemoteSettings>, key?: string | null) {
  const status = remoteApi.status
  if (!status) return
  remoteApi.busy = true
  try {
    const settings = { ...status.settings, ...change }
    remoteApi.status = await serversApi.saveRemoteSettings(
      key === undefined ? settings : { ...settings, key },
    )
    remoteApi.error = ''
  } catch (e) {
    remoteApi.error = errorMessage(e)
    await loadRemote()
  } finally {
    remoteApi.busy = false
  }
  await refresh(true)
}
