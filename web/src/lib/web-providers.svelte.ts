// Where the chat's web searches go, as Settings shows them: SearXNG and its engines (and its
// image engines, which Nektar names a set of, with DuckDuckGo's off until turned on), and
// DuckDuckGo, asked directly when SearXNG doesn't answer. Each can be turned off, and SearXNG's
// engines on, even one SearXNG has off itself; one that's on may be asked only by a search that
// names it. The server keeps the choices and asks only what is on.
import * as webApi from './web-api'
import type { WebProviders } from './web-api'
import { refresh } from './engine.svelte'
import { errorMessage } from './util'

export const webProviders = $state({
  /** null until the server answers */
  status: null as WebProviders | null,
  /** a change is being saved */
  busy: false,
  /** why the last change failed */
  error: '',
})

export async function loadWebProviders() {
  try {
    webProviders.status = await webApi.webProviders()
  } catch {
    webProviders.status = null
  }
}

/** Where the chat's searches go, in words. */
export function webSearchText(status: WebProviders): string {
  if (status.using === 'searxng') {
    const on = status.searxng?.engines.filter((e) => e.on && !e.named).length ?? 0
    return `Searches go to SearXNG, which asks ${on} ${on === 1 ? 'engine' : 'engines'}`
  }
  if (status.using === 'duckduckgo') return 'Searches go to DuckDuckGo'
  return 'Web search is off: nothing that answers is turned on'
}

/** Turns a provider on or off: `duckduckgo`, or one of SearXNG's engines as `searxng/<name>`.
 * An engine turned as SearXNG has it itself is left to SearXNG. */
export async function turnProvider(id: string, on: boolean) {
  const status = webProviders.status
  if (!status) return
  const off = status.off.filter((name) => name !== id)
  const turnedOn = status.on.filter((name) => name !== id)
  const engine = [...(status.searxng?.engines ?? []), ...(status.searxng?.imageEngines ?? [])].find(
    (e) => `searxng/${e.name}` === id,
  )
  if (!engine) {
    if (!on) off.push(id)
  } else if (on && !engine.default) {
    turnedOn.push(id)
  } else if (!on && engine.default) {
    off.push(id)
  }
  await save({ off, on: turnedOn, named: status.named })
}

/** Sets whether one of SearXNG's engines, as `searxng/<name>`, is asked only by a search that
 * names it. It's kept while the engine is off. */
export async function setNamedOnly(id: string, only: boolean) {
  const status = webProviders.status
  if (!status) return
  const named = status.named.filter((name) => name !== id)
  if (only) named.push(id)
  await save({ off: status.off, on: status.on, named })
}

async function save(choices: Parameters<typeof webApi.saveWebProviders>[0]) {
  webProviders.busy = true
  try {
    webProviders.status = await webApi.saveWebProviders(choices)
    webProviders.error = ''
  } catch (e) {
    webProviders.error = errorMessage(e)
    await loadWebProviders()
  } finally {
    webProviders.busy = false
  }
  // whether the chat can search at all may have changed
  await refresh(true)
}
