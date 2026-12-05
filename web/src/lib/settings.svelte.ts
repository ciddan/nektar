// The page's settings, kept in this browser.
import { load, save } from './util'

export interface Settings {
  /** sampling temperature */
  temp: number
  /** output limit; null: none, the model writes until it is done */
  maxTok: number | null
  /** reasoning on (FLM's `think`) */
  reason: boolean
  /** the chosen model's tag */
  model: string | null
  /** whether the Reasoning block starts open while the model is thinking */
  thinkOpenLive: boolean
  /** web search on */
  web: boolean
  /** the system prompt: sent first in every chat; empty: none */
  sys: string
  theme: 'dark' | 'light'
  /** the hummingbird on top of the message box */
  mascot: boolean
}

const KEY = 'nektar.settings'

const DEFAULTS: Settings = {
  temp: 0.7,
  maxTok: null,
  reason: true,
  model: null,
  thinkOpenLive: true,
  web: false,
  sys: '',
  theme: 'dark',
  mascot: true,
}

export const settings: Settings = $state({ ...DEFAULTS, ...load<Partial<Settings>>(KEY) })

$effect.root(() => {
  $effect(() => {
    save(KEY, $state.snapshot(settings))
  })
  $effect(() => {
    document.documentElement.dataset.theme = settings.theme
    try {
      localStorage.setItem('nektar.theme', settings.theme) // read before the page draws (index.html)
    } catch {
      // storage full or off: the theme still applies now
    }
  })
})
