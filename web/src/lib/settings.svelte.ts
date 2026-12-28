// Page preferences shared by the desktop app and local browsers.
import type { Order } from './chat-files'
import { type Limits, limitsFrom } from './limits'
import { TILE_SIZES, type TileSize } from './masonry'
import { reasoningFrom } from './reasoning'
import type { Reasoning } from './server-types'
import { getSettings } from './store-api'

/** How a reply's work is drawn: in one panel, or between the text. */
export type WorkView = 'panel' | 'between'

/** The ways a reply's work can be drawn, as the chat's menus offer them. */
export const WORK_VIEWS: { view: WorkView; label: string; hint: string }[] = [
  { view: 'panel', label: 'In one panel', hint: 'The answer stands alone under it' },
  { view: 'between', label: 'Between the text', hint: 'The text stays where it was written' },
]

/** The page's settings, with every limit the server declares (limits.ts) among them. */
export interface Settings extends Limits {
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
  /** how a reply's work (its thoughts and steps) is drawn, in every chat: in one panel above the
   * answer, or between its text, each stretch where it was done (turn-work.ts) */
  workView: WorkView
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
  /** what an image search lets through */
  imageSafeSearch: SafeSearch
  /** the model is given what it kept from earlier chats, and may keep more (docs/memories.md) */
  memories: boolean
  /** so are models of the remote API: the memories go to it */
  memoriesRemote: boolean
  /** when what the model saves waits for the user */
  memoryApproval: MemoryApproval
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
  /** the conversation list's Projects section folded to its heading (Sidebar.svelte) */
  projectsFolded: boolean
  /** the conversation list's Chats section, the chats in no project, folded to its heading */
  chatsFolded: boolean
  /** the chats last viewed, by id, most recent first, for Ctrl+Tab and the quick-open box
   * (chat-switch.svelte.ts) */
  recentChats: string[]
}

/** what an image search lets through: SearXNG's safe search */
export type SafeSearch = 'off' | 'moderate' | 'strict'
export const SAFE_SEARCH: SafeSearch[] = ['off', 'moderate', 'strict']

/** when what the model saves waits for the user: once something from outside was read in the
 * chat, always, or never */
export type MemoryApproval = 'outside' | 'always' | 'never'
export const MEMORY_APPROVALS: MemoryApproval[] = ['outside', 'always', 'never']

/** A run's time as it's said: "5 minutes", "90 seconds" (sandbox::spoken on the server). */
export function spokenTime(seconds: number) {
  if (seconds === 60) return '1 minute'
  return seconds % 60 === 0 ? `${seconds / 60} minutes` : `${seconds} seconds`
}

const DEFAULTS: Settings = {
  ...limitsFrom({}),
  temp: 0.7,
  maxTok: null,
  reasoning: 'default',
  model: null,
  thinkOpenLive: true,
  workView: 'panel',
  web: false,
  promptId: null,
  theme: 'dark',
  mascot: true,
  monitorTab: 'overview',
  modelsRunner: 'flm',
  advancedTools: true,
  gitHosts: [],
  imageSafeSearch: 'moderate',
  memories: true,
  memoriesRemote: false,
  memoryApproval: 'outside',
  skillsOff: [],
  autoCompact: true,
  filesRail: false,
  filesOrder: 'newest',
  filesView: 'list',
  filesTile: 'medium',
  openProjects: [],
  projectsFolded: false,
  chatsFolded: false,
  recentChats: [],
}

export const settings: Settings = $state({ ...DEFAULTS })

/**
 * The settings as the page keeps them, from what the server has stored: each limit within its
 * bounds, each choice one of those there are. A setting the server has nothing for is left out
 * where the page takes it as it comes, and is the default where the page checks it.
 * `reason` is the on/off setting from before there were levels.
 */
export function fromStored({
  reason,
  ...stored
}: Partial<Settings> & { reason?: unknown }): Partial<Settings> {
  const limits = limitsFrom(stored)
  return {
    ...stored,
    ...limits,
    // from before there were levels: reasoning on was the model's default
    reasoning: reasoningFrom(stored.reasoning) ?? (reason === false ? 'none' : 'default'),
    theme: stored.theme === 'light' ? 'light' : 'dark',
    workView: stored.workView === 'between' ? 'between' : 'panel',
    monitorTab: stored.monitorTab === 'profiling' ? 'profiling' : 'overview',
    modelsRunner: stored.modelsRunner === 'llama' ? 'llama' : 'flm',
    filesRail: stored.filesRail === true,
    projectsFolded: stored.projectsFolded === true,
    chatsFolded: stored.chatsFolded === true,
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
    imageSafeSearch: SAFE_SEARCH.find((s) => s === stored.imageSafeSearch) ?? 'moderate',
    memories: stored.memories !== false,
    memoriesRemote: stored.memoriesRemote === true,
    memoryApproval: MEMORY_APPROVALS.find((a) => a === stored.memoryApproval) ?? 'outside',
    recentChats: Array.isArray(stored.recentChats)
      ? stored.recentChats
          .filter((id): id is string => typeof id === 'string')
          .slice(0, limits.recentKept)
      : [],
  }
}

export async function loadSettings() {
  Object.assign(settings, fromStored(await getSettings()))
  document.documentElement.dataset.theme = settings.theme
}
