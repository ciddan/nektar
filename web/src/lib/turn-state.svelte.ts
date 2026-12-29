// Whether the page is busy with a turn, and with what: a reply, or a summary, that it follows as the
// server writes it, one at a time. chat.svelte.ts begins and follows them; the queue, the jobs and
// the components read it here.
import type { Conv } from './conv-types'
import { store } from './convs.svelte'
import { engine } from './engine.svelte'
import { settings } from './settings.svelte'
import { afterAllWrites } from './store-writes.svelte'
import { startClock } from './turn-clock.svelte'
import { sleep } from './util'

export type Phase =
  | 'idle'
  | 'waiting'
  | 'loading'
  | 'reading'
  /** the model couldn't be reached, was busy or broke off: it is asked again in a moment */
  | 'retrying'
  | 'thinking'
  | 'writing'
  /** writing calls to its tools */
  | 'calling'
  | 'searching'
  /** looking places up for a map */
  | 'locating'
  | 'running'
  | 'cloning'
  | 'installing'
  | 'downloading'
  | 'generating'
  | 'summarizing'
  | 'error'
  | 'stopped'

export const chat = $state({
  busy: false,
  /** the busy work is a reply, not only a summary of the earlier messages */
  replying: false,
  phase: 'idle' as Phase,
  /** the newest preview of a picture being made: the reply's, its step's, as a data URL */
  preview: null as { reply: string; step: number; src: string } | null,
  /** how often the reply being written has told of pictures made in the background: each time
   * there may be a job to follow (jobs.svelte.ts) */
  background: 0,
  /** what the reply is written with, as its turn began: a message that steers it must be for the
   * same model and web search */
  writtenWith: null as { model: string; web: boolean } | null,
  /** why the earlier messages of a conversation couldn't be summarized when asked */
  compactFailed: null as { conv: string; message: string } | null,
})

/** What stops the turn the page is busy with, before the server has it. */
let abort: AbortController | null = null

/** Settles when the turn the page is busy with ends. */
let over: Promise<void> = Promise.resolve()
let markOver = () => {}

/** Settles once the turn the page is busy with now has ended: at once, when there is none. Another
 * may have begun by the time the caller goes on, for one who waited too: whoever wants to begin
 * one looks at `chat.busy` again. */
export const turnOver = () => over

/** A turn begins: the page is busy with it, a reply's or only a summary's, and its clock runs.
 * Answers what stops it. */
export function begin(replying: boolean): AbortController {
  chat.busy = true
  chat.replying = replying
  chat.background = 0
  chat.writtenWith = null
  chat.compactFailed = null
  startClock()
  over = new Promise((resolve) => (markOver = resolve))
  abort = new AbortController()
  return abort
}

/** The turn is over, and leaves the page in `phase`. */
export function finish(phase: Phase) {
  chat.busy = false
  chat.preview = null
  chat.phase = phase
  abort = null
  store.answering = null
  markOver()
}

/** Stops the turn the page is busy with, if the server doesn't have it yet. */
export const stopBeginning = () => abort?.abort()

/** A reply, or a summary, is being written in `conv`. */
export const answeringIn = (conv: Conv | null) => chat.busy && store.answering?.id === conv?.id

/** A reply, or a summary, is being written in the open conversation. */
export const answeringHere = () => answeringIn(store.cur)

/** Settles once the reply the page last asked for has started on the server, or couldn't: a
 * message queued after it needs it saved. */
let started: Promise<unknown> = Promise.resolve()
export const turnStarted = () => started

/** `start` is what has the server start a reply: `turnStarted` waits for it from now on. */
export function starting<T>(start: Promise<T>): Promise<T> {
  started = start.catch(() => {})
  return start
}

/** The settings a turn is written with, as the page has them now. */
export const turnSettings = () => ({
  model: settings.model!,
  temperature: settings.temp,
  web: settings.web && engine.webOk,
  maxTokens: settings.maxTok || null,
})

/** Waits, a moment at most, for what the server reads a turn from: the conversation, its prompt,
 * the skills. */
export const afterSaves = () => Promise.race([afterAllWrites(), sleep(3000)])
