// The chat's web searches: whether there are any, and where they go.
import { getJson, postJson } from './http'

export const webStatus = () => getJson<{ search: boolean; engine?: string }>('/web/status')

/** Where the chat's web searches go (web-providers.svelte.ts). */
export interface WebProviders {
  /** null when Nektar wasn't given a SearXNG address */
  searxng: {
    address: string
    answers: boolean
    /** its engines for a general search: whether it's on, whether SearXNG has it on itself, which
     * it is unless Settings turned it, and whether only a search naming it asks it, when on */
    engines: { name: string; on: boolean; default: boolean; named: boolean }[]
    /** its image engines Settings lists, under their groups: whether it's on, whether
     * it would be if Settings hadn't turned it (Nektar's default, else SearXNG's), and whether
     * only a search naming it asks it, when on */
    imageEngines: { name: string; group: string; on: boolean; default: boolean; named: boolean }[]
  } | null
  /** asked directly when SearXNG doesn't answer; `paused`: seconds left after its bot check */
  duckduckgo: { on: boolean; paused: number | null }
  /** where a search goes now; null: nowhere, as nothing that answers is on */
  using: 'searxng' | 'duckduckgo' | null
  /** what Settings turned off: `duckduckgo`, and SearXNG's engines as `searxng/<name>` */
  off: string[]
  /** SearXNG's engines Settings turned on, as `searxng/<name>` */
  on: string[]
  /** SearXNG's engines only a search naming them asks, as `searxng/<name>` */
  named: string[]
  /** the last search since Nektar started: results by engine, and engines that didn't answer */
  last: {
    provider: 'searxng' | 'duckduckgo'
    at: number
    engines: Record<string, number>
    unresponsive: { name: string; reason: string }[]
  } | null
}

export const webProviders = () => getJson<WebProviders>('/web/providers')

export const saveWebProviders = (choices: Pick<WebProviders, 'off' | 'on' | 'named'>) =>
  postJson<WebProviders>('/web/providers', choices)
