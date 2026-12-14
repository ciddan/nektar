// Page preferences shared by the desktop app and local browsers.
import type { Order } from './chat-files'
import { TILE_SIZES, type TileSize } from './masonry'
import { reasoningFrom } from './reasoning'
import type { Reasoning } from './server-types'
import { getSettings, putSettings } from './store-api'
import { queueWrite } from './store-writes.svelte'

export interface Settings {
  /** sampling temperature */
  temp: number
  /** output limit; null: none, the model writes until it is done */
  maxTok: number | null
  /** how much new chats' models reason: the last level chosen (each chat keeps its own) */
  reasoning: Reasoning
  /** the chosen model: FastFlowLM's tag or llama.cpp's id */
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
  /** the Monitor's open tab */
  monitorTab: 'overview' | 'profiling'
  /** the runner whose models the Models view shows, when there are two */
  modelsRunner: 'flm' | 'llama'
  /** "Running code": the model runs code in the sandbox, where Podman is installed, and the
   * originals of attached files are kept for it. On unless turned off. */
  advancedTools: boolean
  /** the user's own git hosts, `host` or `host:port`, that the sandbox's repositories may be
   * cloned from besides GitHub and GitLab */
  gitHosts: string[]
  /** how many times the model may run code in one answer */
  codeRuns: number
  /** how much of what a run prints the model reads, in characters */
  codeOutput: number
  /** the skills that come with Nektar the user turned off, by id: they can't be deleted */
  skillsOff: string[]
  /** a turn summarizes the older messages first when the context is too full */
  autoCompact: boolean
  /** the files rail beside a chat open (FilesRail.svelte) */
  filesRail: boolean
  /** the order of the chat's files, in the rail and on a phone's sheet */
  filesOrder: Order
  /** the Files page as a list or a gallery of tiles (views/Files.svelte) */
  filesView: 'list' | 'gallery'
  /** how wide the gallery's tiles are */
  filesTile: TileSize
  /** the projects shown open in the conversation list, by id (projects.svelte.ts) */
  openProjects: string[]
}

/** the bounds of the code limits, as the server keeps them (CodeLimits in turns/tools/code.rs) */
export const CODE_RUNS = { default: 100, least: 1, most: 1000 }
export const CODE_OUTPUT = { default: 40_000, least: 1000, most: 65_536 }

/** A whole number within `bounds`; their default for anything else. */
export function within(value: unknown, bounds: { default: number; least: number; most: number }) {
  if (typeof value !== 'number' || !Number.isInteger(value)) return bounds.default
  return Math.min(Math.max(value, bounds.least), bounds.most)
}

const DEFAULTS: Settings = {
  temp: 0.7,
  maxTok: null,
  reasoning: 'default',
  model: null,
  thinkOpenLive: true,
  web: false,
  promptId: null,
  theme: 'dark',
  mascot: true,
  monitorTab: 'overview',
  modelsRunner: 'flm',
  advancedTools: true,
  gitHosts: [],
  codeRuns: CODE_RUNS.default,
  codeOutput: CODE_OUTPUT.default,
  skillsOff: [],
  autoCompact: true,
  filesRail: false,
  filesOrder: 'newest',
  filesView: 'list',
  filesTile: 'medium',
  openProjects: [],
}

export const settings: Settings = $state({ ...DEFAULTS })

export async function loadSettings() {
  // `reason`: the on/off setting from before there were levels
  const { reason, ...stored }: Partial<Settings> & { reason?: unknown } = await getSettings()
  Object.assign(settings, stored, {
    // from before there were levels: reasoning on was the model's default
    reasoning: reasoningFrom(stored.reasoning) ?? (reason === false ? 'none' : 'default'),
    theme: stored.theme === 'light' ? 'light' : 'dark',
    monitorTab: stored.monitorTab === 'profiling' ? 'profiling' : 'overview',
    modelsRunner: stored.modelsRunner === 'llama' ? 'llama' : 'flm',
    filesRail: stored.filesRail === true,
    filesOrder: stored.filesOrder === 'oldest' ? 'oldest' : 'newest',
    filesView: stored.filesView === 'gallery' ? 'gallery' : 'list',
    filesTile: TILE_SIZES.find((size) => size === stored.filesTile) ?? 'medium',
    gitHosts: Array.isArray(stored.gitHosts)
      ? stored.gitHosts.filter((h): h is string => typeof h === 'string')
      : [],
    skillsOff: Array.isArray(stored.skillsOff)
      ? stored.skillsOff.filter((id): id is string => typeof id === 'string')
      : [],
    openProjects: Array.isArray(stored.openProjects)
      ? stored.openProjects.filter((id): id is string => typeof id === 'string')
      : [],
    codeRuns: within(stored.codeRuns, CODE_RUNS),
    codeOutput: within(stored.codeOutput, CODE_OUTPUT),
  })
  document.documentElement.dataset.theme = settings.theme
}

export function watchSettings() {
  let previous = $state.snapshot(settings)
  return $effect.root(() => {
    $effect(() => {
      const current = $state.snapshot(settings)
      document.documentElement.dataset.theme = current.theme
      // a list is a new one in each snapshot: compared by what it holds
      const changed = (Object.keys(current) as (keyof Settings)[]).filter(
        (key) => JSON.stringify(current[key]) !== JSON.stringify(previous[key]),
      )
      if (!changed.length) return
      previous = current
      const delay = changed.every((key) => key === 'temp' || key === 'maxTok') ? 250 : 0
      queueWrite(
        'settings',
        { label: 'settings', run: () => putSettings(current) },
        {
          delay,
          replace: true,
        },
      )
    })
  })
}
