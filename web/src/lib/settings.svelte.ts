// The page's settings, kept in this browser.
import { migratePrompt, prompts } from './prompts.svelte'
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
  /** The last system prompt chosen, used by new chats. */
  promptId: string | null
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
  promptId: null,
  theme: 'dark',
  mascot: true,
}

const { sys, ...stored } = load<Partial<Settings> & { sys?: string }>(KEY) ?? {}
export const legacyPromptId = sys?.trim() ? migratePrompt(sys) : null
let keepLegacy = !!legacyPromptId && !prompts.saved
export const settings: Settings = $state({
  ...DEFAULTS,
  ...stored,
  promptId: stored.promptId === undefined ? legacyPromptId : stored.promptId,
})

$effect.root(() => {
  $effect(() => {
    const snapshot = $state.snapshot(settings)
    // Keep the original text if the library could not be written.
    if (keepLegacy && prompts.saved) keepLegacy = false
    save(KEY, keepLegacy ? { ...snapshot, sys } : snapshot)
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
