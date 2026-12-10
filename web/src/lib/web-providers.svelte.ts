// Where the chat's web searches go, as Settings shows them: SearXNG and its engines, and
// DuckDuckGo, asked directly when SearXNG doesn't answer. Each can be turned off, and SearXNG's
// engines on, even one SearXNG has off itself; the server keeps the choice and asks only what is
// on.
import * as api from './api'
import { refresh } from './engine.svelte'

export const webProviders = $state({
  /** null until the server answers */
  status: null as api.WebProviders | null,
  /** a change is being saved */
  busy: false,
  /** why the last change failed */
  error: '',
})

export async function loadWebProviders() {
  try {
    webProviders.status = await api.webProviders()
  } catch {
    webProviders.status = null
  }
}

/** Turns a provider on or off: `duckduckgo`, or one of SearXNG's engines as `searxng/<name>`.
 * An engine turned as SearXNG has it itself is left to SearXNG. */
export async function turnProvider(id: string, on: boolean) {
  const status = webProviders.status
  if (!status) return
  const off = status.off.filter((name) => name !== id)
  const turnedOn = status.on.filter((name) => name !== id)
  const engine = status.searxng?.engines.find((e) => `searxng/${e.name}` === id)
  if (!engine) {
    if (!on) off.push(id)
  } else if (on && !engine.default) {
    turnedOn.push(id)
  } else if (!on && engine.default) {
    off.push(id)
  }
  webProviders.busy = true
  try {
    webProviders.status = await api.saveWebProviders({ off, on: turnedOn })
    webProviders.error = ''
  } catch (e) {
    webProviders.error = e instanceof Error ? e.message : String(e)
    await loadWebProviders()
  } finally {
    webProviders.busy = false
  }
  // whether the chat can search at all may have changed
  await refresh(true)
}
