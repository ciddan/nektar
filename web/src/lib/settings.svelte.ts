// Page preferences shared by the desktop app and local browsers.
import type { Order } from './chat-files'
import { TILE_SIZES, type TileSize } from './masonry'
import { reasoningFrom } from './reasoning'
import type { Reasoning } from './server-types'
import { getSettings, putSettings } from './store-api'
import { queueWrite } from './store-writes.svelte'

/** How a reply's work is drawn: in one panel, or between the text. */
export type WorkView = 'panel' | 'between'

/** The ways a reply's work can be drawn, as the chat's menus offer them. */
export const WORK_VIEWS: { view: WorkView; label: string; hint: string }[] = [
  { view: 'panel', label: 'In one panel', hint: 'The answer stands alone under it' },
  { view: 'between', label: 'Between the text', hint: 'The text stays where it was written' },
]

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
  /** how many times the model may run code in one answer */
  codeRuns: number
  /** how much of what a run prints the model reads, in characters */
  codeOutput: number
  /** how long a run may take, in seconds */
  codeTime: number
  /** how much memory a run may use, in GB */
  codeMemory: number
  /** how much swap a run may use besides its memory, in GB */
  codeSwap: number
  /** how many of the files code writes to /work/out an answer keeps */
  codeFiles: number
  /** how many pictures the model may look at (view_image) in one answer: in the sandbox, and
   * those its image searches found */
  codeViews: number
  /** how many rounds of one answer may search the web or open pages */
  webRounds: number
  /** how many pictures an image search returns, unless the model asks for fewer */
  imageResults: number
  /** what an image search lets through */
  imageSafeSearch: SafeSearch
  /** how large the code's scratch folder (/work/scratch) may be, in MB: it is in the sandbox's
   * memory */
  codeScratchMb: number
  /** how large a git repository cloned for the code may be on disk, its history included, in MB */
  cloneMb: number
  /** how large a chat's set of installed packages may be, each language's, in MB */
  packagesMb: number
  /** how large the packages' download cache, which every chat shares, may be, in MB */
  packageCacheMb: number
  /** how many times the model may run a ComfyUI workflow in one answer */
  imageRuns: number
  /** how long a picture another app sent is kept after it was last sent or used, in minutes */
  appPictureMinutes: number
  /** the largest picture another app may send, in megabytes */
  appPictureMegabytes: number
  /** how large a file the model downloads for its code may be, in MB */
  downloadMb: number
  /** how long a download may take, in seconds */
  downloadTime: number
  /** how many files one answer may download */
  downloads: number
  /** how many documents a search of the model's lists */
  documentsListed: number
  /** how many times the model may search or read documents in one answer */
  documentReads: number
  /** how much of a document one read gives the model, in characters */
  documentsReadChars: number
  /** how many files a document carries */
  documentFiles: number
  /** how large a document's file may be, in MB */
  documentFileMb: number
  /** how many changes to documents the model may propose in one answer */
  documentProposals: number
  /** the model is given what it kept from earlier chats, and may keep more (docs/memories.md) */
  memories: boolean
  /** so are models of the remote API: the memories go to it */
  memoriesRemote: boolean
  /** when what the model saves waits for the user */
  memoryApproval: MemoryApproval
  /** how many tokens the memories may take at the start of a chat */
  memoryTokens: number
  /** how long a memory's line may be, in characters */
  memoryLineChars: number
  /** how long a memory's details may be, in characters */
  memoryDetailsChars: number
  /** how many memories one answer may save, update and forget */
  memorySaves: number
  /** how many times one answer may read or search memories */
  memoryReads: number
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
  /** how many days a deleted chat waits in the bin before it goes for good (bin.svelte.ts) */
  binDays: number
  /** the chats last viewed, by id, most recent first, for Ctrl+Tab and the quick-open box
   * (chat-switch.svelte.ts) */
  recentChats: string[]
  /** how many chats `recentChats` keeps */
  recentKept: number
}

/** the bounds of the code limits, as the server keeps them (CodeLimits in turns/tools/code.rs) */
export const CODE_RUNS = { default: 20, least: 1, most: 1000 }
export const CODE_OUTPUT = { default: 40_000, least: 1000, most: 65_536 }
export const CODE_TIME = { default: 300, least: 5, most: 3600 }
export const CODE_MEMORY = { default: 2, least: 1, most: 32 }
export const CODE_SWAP = { default: 1, least: 0, most: 32 }
export const CODE_FILES = { default: 100, least: 1, most: 1000 }
export const CODE_VIEWS = { default: 50, least: 1, most: 500 }
export const CODE_SCRATCH_MB = { default: 200, least: 10, most: 4096 }
export const CLONE_MB = { default: 200, least: 1, most: 4096 }
export const PACKAGES_MB = { default: 2048, least: 1, most: 16_384 }
export const PACKAGE_CACHE_MB = { default: 20_480, least: 512, most: 204_800 }
/** the bounds of the rounds of searches and pages in one answer, as the server keeps them
 * (web_rounds in turns/tools/web.rs) */
export const WEB_ROUNDS = { default: 10, least: 1, most: 100 }
/** the bounds of an image search's pictures, as the server keeps them (ImageSearching in
 * turns/tools/image_search.rs) */
export const IMAGE_RESULTS = { default: 12, least: 1, most: 50 }
/** what an image search lets through: SearXNG's safe search */
export type SafeSearch = 'off' | 'moderate' | 'strict'
export const SAFE_SEARCH: SafeSearch[] = ['off', 'moderate', 'strict']
/** the bounds of the workflow runs of an answer, as the server keeps them (image_runs in
 * turns/tools/image.rs) */
export const IMAGE_RUNS = { default: 4, least: 1, most: 100 }
/** the bounds of what Nektar keeps of the pictures other apps send, as the server keeps them
 * (Limits in app_pictures.rs) */
export const APP_PICTURE_MINUTES = { default: 60, least: 5, most: 24 * 60 }
export const APP_PICTURE_MB = { default: 16, least: 1, most: 64 }
/** the bounds of the download limits, as the server keeps them (DownloadLimits in
 * turns/tools/download.rs) */
export const DOWNLOAD_MB = { default: 50, least: 1, most: 1024 }
export const DOWNLOAD_TIME = { default: 60, least: 5, most: 600 }
export const DOWNLOADS = { default: 10, least: 1, most: 100 }

/** the bounds of the limits on documents, as the server keeps them (DocumentLimits in
 * store/documents.rs) */
export const DOCUMENTS_LISTED = { default: 20, least: 1, most: 200 }
export const DOCUMENT_READS = { default: 20, least: 1, most: 200 }
export const DOCUMENTS_READ_CHARS = { default: 12_000, least: 1000, most: 100_000 }
export const DOCUMENT_FILES = { default: 20, least: 1, most: 200 }
/** as large as the page uploads a file */
export const DOCUMENT_FILE_MB = { default: 16, least: 1, most: 100 }
export const DOCUMENT_PROPOSALS = { default: 50, least: 1, most: 500 }

/** when what the model saves waits for the user: once something from outside was read in the
 * chat, always, or never */
export type MemoryApproval = 'outside' | 'always' | 'never'
export const MEMORY_APPROVALS: MemoryApproval[] = ['outside', 'always', 'never']
/** the bounds of the limits on memories, as the server keeps them (MemoryLimits in
 * store/memories.rs) */
export const MEMORY_TOKENS = { default: 1000, least: 100, most: 20_000 }
export const MEMORY_LINE_CHARS = { default: 200, least: 80, most: 1000 }
export const MEMORY_DETAILS_CHARS = { default: 4000, least: 500, most: 50_000 }
export const MEMORY_SAVES = { default: 10, least: 1, most: 100 }
export const MEMORY_READS = { default: 10, least: 1, most: 100 }

/** the bounds of the days a chat waits in the bin, as the server keeps them (BinDays in
 * store/bin.rs) */
export const BIN_DAYS = { default: 3, least: 1, most: 30 }

/** the bounds of how many recently viewed chats are kept for switching to (chat-switch.svelte.ts) */
export const RECENT_KEPT = { default: 20, least: 5, most: 100 }

/** A run's time as it's said: "5 minutes", "90 seconds" (sandbox::spoken on the server). */
export function spokenTime(seconds: number) {
  if (seconds === 60) return '1 minute'
  return seconds % 60 === 0 ? `${seconds / 60} minutes` : `${seconds} seconds`
}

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
  workView: 'panel',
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
  codeTime: CODE_TIME.default,
  codeMemory: CODE_MEMORY.default,
  codeSwap: CODE_SWAP.default,
  codeFiles: CODE_FILES.default,
  codeViews: CODE_VIEWS.default,
  webRounds: WEB_ROUNDS.default,
  imageResults: IMAGE_RESULTS.default,
  imageSafeSearch: 'moderate',
  codeScratchMb: CODE_SCRATCH_MB.default,
  cloneMb: CLONE_MB.default,
  packagesMb: PACKAGES_MB.default,
  packageCacheMb: PACKAGE_CACHE_MB.default,
  imageRuns: IMAGE_RUNS.default,
  appPictureMinutes: APP_PICTURE_MINUTES.default,
  appPictureMegabytes: APP_PICTURE_MB.default,
  downloadMb: DOWNLOAD_MB.default,
  downloadTime: DOWNLOAD_TIME.default,
  downloads: DOWNLOADS.default,
  documentsListed: DOCUMENTS_LISTED.default,
  documentReads: DOCUMENT_READS.default,
  documentsReadChars: DOCUMENTS_READ_CHARS.default,
  documentFiles: DOCUMENT_FILES.default,
  documentFileMb: DOCUMENT_FILE_MB.default,
  documentProposals: DOCUMENT_PROPOSALS.default,
  memories: true,
  memoriesRemote: false,
  memoryApproval: 'outside',
  memoryTokens: MEMORY_TOKENS.default,
  memoryLineChars: MEMORY_LINE_CHARS.default,
  memoryDetailsChars: MEMORY_DETAILS_CHARS.default,
  memorySaves: MEMORY_SAVES.default,
  memoryReads: MEMORY_READS.default,
  skillsOff: [],
  autoCompact: true,
  filesRail: false,
  filesOrder: 'newest',
  filesView: 'list',
  filesTile: 'medium',
  openProjects: [],
  projectsFolded: false,
  chatsFolded: false,
  binDays: BIN_DAYS.default,
  recentChats: [],
  recentKept: RECENT_KEPT.default,
}

export const settings: Settings = $state({ ...DEFAULTS })

export async function loadSettings() {
  // `reason`: the on/off setting from before there were levels
  const { reason, ...stored }: Partial<Settings> & { reason?: unknown } = await getSettings()
  Object.assign(settings, stored, {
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
    codeRuns: within(stored.codeRuns, CODE_RUNS),
    codeOutput: within(stored.codeOutput, CODE_OUTPUT),
    codeTime: within(stored.codeTime, CODE_TIME),
    codeMemory: within(stored.codeMemory, CODE_MEMORY),
    codeSwap: within(stored.codeSwap, CODE_SWAP),
    codeFiles: within(stored.codeFiles, CODE_FILES),
    codeViews: within(stored.codeViews, CODE_VIEWS),
    webRounds: within(stored.webRounds, WEB_ROUNDS),
    imageResults: within(stored.imageResults, IMAGE_RESULTS),
    imageSafeSearch: SAFE_SEARCH.find((s) => s === stored.imageSafeSearch) ?? 'moderate',
    codeScratchMb: within(stored.codeScratchMb, CODE_SCRATCH_MB),
    cloneMb: within(stored.cloneMb, CLONE_MB),
    packagesMb: within(stored.packagesMb, PACKAGES_MB),
    packageCacheMb: within(stored.packageCacheMb, PACKAGE_CACHE_MB),
    imageRuns: within(stored.imageRuns, IMAGE_RUNS),
    appPictureMinutes: within(stored.appPictureMinutes, APP_PICTURE_MINUTES),
    appPictureMegabytes: within(stored.appPictureMegabytes, APP_PICTURE_MB),
    downloadMb: within(stored.downloadMb, DOWNLOAD_MB),
    downloadTime: within(stored.downloadTime, DOWNLOAD_TIME),
    downloads: within(stored.downloads, DOWNLOADS),
    documentsListed: within(stored.documentsListed, DOCUMENTS_LISTED),
    documentReads: within(stored.documentReads, DOCUMENT_READS),
    documentsReadChars: within(stored.documentsReadChars, DOCUMENTS_READ_CHARS),
    documentFiles: within(stored.documentFiles, DOCUMENT_FILES),
    documentFileMb: within(stored.documentFileMb, DOCUMENT_FILE_MB),
    documentProposals: within(stored.documentProposals, DOCUMENT_PROPOSALS),
    memories: stored.memories !== false,
    memoriesRemote: stored.memoriesRemote === true,
    memoryApproval: MEMORY_APPROVALS.find((a) => a === stored.memoryApproval) ?? 'outside',
    memoryTokens: within(stored.memoryTokens, MEMORY_TOKENS),
    memoryLineChars: within(stored.memoryLineChars, MEMORY_LINE_CHARS),
    memoryDetailsChars: within(stored.memoryDetailsChars, MEMORY_DETAILS_CHARS),
    memorySaves: within(stored.memorySaves, MEMORY_SAVES),
    memoryReads: within(stored.memoryReads, MEMORY_READS),
    binDays: within(stored.binDays, BIN_DAYS),
    recentKept: within(stored.recentKept, RECENT_KEPT),
  })
  settings.recentChats = Array.isArray(stored.recentChats)
    ? stored.recentChats
        .filter((id): id is string => typeof id === 'string')
        .slice(0, settings.recentKept)
    : []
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
