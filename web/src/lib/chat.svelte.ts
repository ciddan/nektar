// A chat turn, run by the server: the page starts it, follows its events onto the conversation,
// and can stop it. The server builds the request, streams the reply, searches the web and loads
// skills, summarizes the older messages when the context is full, names a new conversation, and
// saves it all as it goes, whether or not a page follows.
import { contextSize, cutFor } from './context.svelte'
import {
  branchQuestion,
  fromStored,
  keepCur,
  newConv,
  newMsg,
  refreshConversations,
  saveTurn,
  setReplyAside,
  store,
  summaryOf,
  type Conv,
  type Msg,
} from './convs.svelte'
import { engine } from './engine.svelte'
import { getConversation, markRead } from './store-api'
import { loadJobs } from './jobs.svelte'
import { afterAllWrites } from './store-writes.svelte'
import {
  TurnError,
  runningTurn,
  startTurn,
  stopTurn,
  turnEvents,
  type TurnEnd,
  type TurnEvent,
} from './turns-api'
import { settings } from './settings.svelte'
import { findSkill } from './skills.svelte'
import { composer } from './drafts.svelte'

export type Phase =
  | 'idle'
  | 'waiting'
  | 'loading'
  | 'reading'
  | 'thinking'
  | 'writing'
  /** writing calls to its tools */
  | 'calling'
  | 'searching'
  | 'running'
  | 'generating'
  | 'summarizing'
  | 'error'
  | 'stopped'

export const chat = $state({
  busy: false,
  /** the busy work is a reply, not only a summary of the earlier messages */
  replying: false,
  phase: 'idle' as Phase,
  /** while a reply streams: when it started, when the first token came, tokens counted */
  t0: 0,
  /** when the model's load began: after the wait for ComfyUI, if there was one */
  tLoad: 0,
  /** when the prompt reading began: t0, or the end of the model's load */
  tRead: 0,
  tFirst: 0,
  tokens: 0,
  /** time since the first token that the model wasn't writing (a tool, a picture, a reload), in
   * ms, and when the present such stretch began (0: the model is writing) */
  tAway: 0,
  awaySince: 0,
  /** the newest preview of a picture being made: the reply's, its step's, as a data URL */
  preview: null as { reply: string; step: number; src: string } | null,
  /** why the earlier messages of a conversation couldn't be summarized when asked */
  compactFailed: null as { conv: string; message: string } | null,
})

let abort: AbortController | null = null

/** The phase before a model's load ends: the wait for ComfyUI to be done with the GPU, then the
 * load, whose start is noted. */
function loadPhase(state: 'waiting' | 'loading' | undefined): Phase {
  if (state === 'waiting') return 'waiting'
  chat.tLoad = performance.now()
  return 'loading'
}

/** A reply, or a summary, is being written in the open conversation. */
export const answeringHere = () => chat.busy && store.answering?.id === store.cur?.id

/**
 * A summary of the shown branch's messages before `m`, for a conversation forked from it: the
 * one on `m`, which already says it, or one the model writes now. Nothing when no message comes
 * before it. Throws when it couldn't, or was stopped.
 */
export async function summaryBefore(cur: Conv, m: Msg): Promise<string> {
  const cut = cur.messages.indexOf(m)
  if (m.summary) return m.summary
  if (cut <= 0) return ''
  if (chat.busy) throw new Error('Nektar is answering in another chat.')
  if (!settings.model) throw new Error('Choose a model first.')
  chat.busy = true
  chat.replying = false
  chat.compactFailed = null
  const ctl = new AbortController()
  abort = ctl
  chat.t0 = performance.now()
  chat.tFirst = 0
  chat.tokens = 0
  chat.tAway = 0
  chat.awaySince = 0
  try {
    const end = await summaryTurn(cur, ctl.signal, 'summary', m.id)
    if (end.summary) {
      chat.phase = 'idle'
      return end.summary
    }
    chat.phase = end.stopped ? 'stopped' : 'error'
    throw new Error(end.stopped ? 'Stopped.' : (end.error ?? 'The model wrote nothing.'))
  } finally {
    chat.busy = false
    if (abort === ctl) abort = null
  }
}

const failure = (e: unknown) => (e instanceof Error ? e.message : String(e))

/** Summarizes everything before the last question, to free up the open conversation's context.
 * The server writes the summary and keeps it on the question. */
export async function compactNow() {
  const cur = store.cur
  const model = settings.model
  const size = contextSize(model)
  if (chat.busy || store.loading || !cur || !model || !size) return
  if (cutFor(cur.messages, cur.messages.length, size, true) === null) return
  chat.busy = true
  chat.replying = false
  chat.compactFailed = null
  store.answering = cur
  const ctl = new AbortController()
  abort = ctl
  chat.t0 = performance.now()
  chat.tFirst = 0
  chat.tokens = 0
  chat.tAway = 0
  chat.awaySince = 0
  const end = await summaryTurn(cur, ctl.signal, 'compact')
  const failed = end.summary || end.stopped || ctl.signal.aborted ? '' : (end.error ?? '')
  chat.busy = false
  chat.phase = failed ? 'error' : end.summary ? 'idle' : 'stopped'
  if (abort === ctl) abort = null
  if (failed) chat.compactFailed = { conv: cur.id, message: failed }
  store.answering = null
}

/** Sends what the user wrote, and follows the reply. */
export async function submit(text: string, extra?: Pick<Msg, 'images' | 'docs' | 'files'>) {
  if (chat.busy || store.loading || !settings.model) return
  const cur = store.cur ?? newConv()
  keepCur(extra?.docs?.[0]?.name || text || 'Image')
  cur.messages.push(newMsg(cur, { role: 'user', content: text, ...extra }))
  await replyTurn('send')
}

/** Sends question `m` again with `text` in its place, as a new branch beside it, and follows the
 * reply. */
export async function sendEdited(m: Msg, text: string) {
  const cur = store.cur
  if (chat.busy || store.loading || !settings.model || !cur) return
  if (!branchQuestion(cur, m, text)) return
  await replyTurn('send')
}

/** Has a reply that was cut off go on, in the same message. */
export async function continueReply() {
  const cur = store.cur
  if (chat.busy || !settings.model || cur?.messages.at(-1)?.role !== 'assistant') return
  await replyTurn('continue')
}

/** Writes the answer again, beside the last one, which is kept as another branch. */
export async function regenerate() {
  const cur = store.cur
  if (chat.busy || !settings.model || !cur) return
  setReplyAside(cur)
  if (cur.messages.at(-1)?.role !== 'user') return
  await replyTurn('again')
}

export function stop() {
  abort?.abort()
  if (following) void stopTurn(following).catch(() => {})
}

/** The turn run by the server whose events the page follows, to stop it. */
let following: string | null = null

/** How long the stream of a turn's events may be quiet: the server says it's there every 15 s. */
const QUIET_FOR = 25_000

/** Waits before following a turn again: longer after each try, until the page is shown again. */
function beforeRetry(tries: number) {
  return new Promise<void>((resolve) => {
    const done = () => {
      clearTimeout(timer)
      document.removeEventListener('visibilitychange', shown)
      resolve()
    }
    const shown = () => {
      if (document.visibilityState === 'visible') done()
    }
    const timer = setTimeout(done, Math.min(500 * 2 ** tries, 5000))
    document.addEventListener('visibilitychange', shown)
  })
}

/** Seconds the model has spent writing since its first token, at `now`: what its live speed is
 * worked out over, not the time it spent on a tool, a picture, or loading again after one. */
export function writingSeconds(now: number): number {
  if (!chat.tFirst) return 0
  const away = chat.tAway + (chat.awaySince ? now - chat.awaySince : 0)
  return Math.max(0, now - chat.tFirst - away) / 1000
}

/** A token came: a stretch away from writing, if there was one, is over. */
function counted() {
  const now = performance.now()
  chat.tFirst ||= now
  if (chat.awaySince) {
    chat.tAway += now - chat.awaySince
    chat.awaySince = 0
  }
  chat.tokens++
}

/** A phase the server names, as the page shows it, with the times the stats need. */
function enterPhase(phase: string) {
  const writing = phase === 'thinking' || phase === 'writing' || phase === 'calling'
  if (chat.tFirst && !writing && !chat.awaySince) chat.awaySince = performance.now()
  if (phase === 'loading' || phase === 'waiting') chat.phase = loadPhase(phase)
  else {
    if (chat.phase === 'loading' || chat.phase === 'waiting') chat.tRead = performance.now()
    chat.phase = phase as Phase
  }
}

/** One of a turn's events, onto its conversation `conv` and the reply being written, `a`. */
function applyEvent(conv: Conv, a: Msg | null, event: TurnEvent) {
  switch (event.type) {
    case 'phase':
      enterPhase(event.phase)
      return
    case 'summary': {
      const kept = conv.messages.find((m) => m.id === event.message)
      if (kept) kept.summary = event.summary
      return
    }
    case 'title':
      conv.title = event.title
      void refreshConversations()
      return
  }
  if (!a) return
  switch (event.type) {
    case 'start':
      // from the start: what the page had of it may be part of what follows
      for (const field of ['steps', 'sources', 'skills', 'error', 'stats'] as const) delete a[field]
      Object.assign(a, event.reply)
      break
    case 'reasoning':
      counted()
      a.reasoning = (a.reasoning ?? '') + event.text
      break
    case 'content':
      counted()
      a.content += event.text
      break
    case 'reply':
      Object.assign(a, event.fields)
      // pictures being made in the background: followed from now on (jobs.svelte.ts)
      if (event.fields.steps?.some((s) => s.kind === 'image' && s.background)) void loadJobs()
      break
    case 'preview':
      chat.preview = { reply: a.id, step: event.step, src: event.src }
      break
    case 'end':
      if (event.reply) Object.assign(a, event.reply)
      break
  }
}

/**
 * Follows a turn's events with `apply`; answers its end, or nothing when the server no longer
 * has the turn (it restarted). A stream that drops, or goes quiet, is followed again from the
 * last event, at once when the page is shown again. What comes after the end (a conversation's
 * new title) is followed on, but not again once the stream drops.
 */
function followTurn(turn: string, apply: (event: TurnEvent) => void): Promise<TurnEnd | null> {
  return new Promise((ended) => void follow(turn, apply, ended))
}

async function follow(
  turn: string,
  apply: (event: TurnEvent) => void,
  ended: (end: TurnEnd | null) => void,
) {
  following = turn
  let finished = false
  let seen = 0
  let heard = Date.now()
  let stream: AbortController | null = null
  const watch = setInterval(() => {
    if (Date.now() - heard > QUIET_FOR) stream?.abort()
  }, 5000)
  const shown = () => {
    if (document.visibilityState === 'visible' && Date.now() - heard > 5000) stream?.abort()
  }
  document.addEventListener('visibilitychange', shown)
  try {
    for (let tries = 0; ; tries++) {
      stream = new AbortController()
      heard = Date.now()
      try {
        for await (const { id, event } of turnEvents(turn, seen, stream.signal)) {
          heard = Date.now()
          // a preview isn't numbered: the stream goes on from the last event that is
          if (id) seen = id
          tries = 0
          apply(event)
          if (event.type === 'end') {
            finished = true
            if (following === turn) following = null
            ended(event)
          }
        }
        // the server closed the stream: there is no more
        if (finished) return
      } catch (e) {
        if (finished || (e instanceof TurnError && e.status === 404)) return
      }
      await beforeRetry(tries)
    }
  } finally {
    if (following === turn) following = null
    clearInterval(watch)
    document.removeEventListener('visibilitychange', shown)
    if (!finished) ended(null)
  }
}

/** A reply whose turn the server no longer has, as it saved it. */
async function savedReply(conv: Conv, a: Msg) {
  const saved = await getConversation(conv.id).catch(() => null)
  const reply = saved?.messages.find((m) => m.id === a.id)
  if (reply) Object.assign(a, reply)
  if (!a.finish || a.finish === 'running') a.finish = 'incomplete'
}

/** The page's state once a turn it followed has ended. */
function turnEnded(a: Msg) {
  chat.busy = false
  chat.preview = null
  chat.phase = a.finish === 'error' ? 'error' : a.finish === 'aborted' ? 'stopped' : 'idle'
  abort = null
  store.answering = null
  void refreshConversations()
  void loadJobs()
}

/** The settings a turn is written with, as the page has them now. */
const turnSettings = () => ({
  model: settings.model!,
  temperature: settings.temp,
  reasoning: settings.reason,
  web: settings.web && engine.webOk,
  maxTokens: settings.maxTok || null,
})

/** Waits, a moment at most, for what the server reads a turn from: the conversation, its prompt,
 * the skills. */
const afterSaves = () =>
  Promise.race([afterAllWrites(), new Promise((resolve) => setTimeout(resolve, 3000))])

/**
 * A reply written by the server, in the open conversation: to its last question, new ("send")
 * or answered again beside the reply set aside ("again"); or the last reply going on
 * ("continue"). The page shows the reply at once, under the id it makes, and follows the turn.
 */
async function replyTurn(kind: 'send' | 'again' | 'continue') {
  const cur = store.cur!
  chat.busy = true
  chat.replying = true
  chat.compactFailed = null
  // the reply goes on in this conversation when another is opened
  store.answering = cur
  const ctl = new AbortController()
  abort = ctl
  let a: Msg
  if (kind === 'continue') {
    a = cur.messages.at(-1)!
    a.content = a.content.replace(/\s+$/, '')
  } else {
    cur.messages.push(newMsg(cur, { role: 'assistant', content: '', reasoning: '' }))
    a = cur.messages.at(-1)! // the reactive copy
  }
  delete a.finish
  delete a.error
  chat.tFirst = 0
  chat.tokens = 0
  chat.tAway = 0
  chat.awaySince = 0
  // the question, which a new reply follows
  const at = cur.messages.length - 2
  // the skill chosen in the open chat's draft, which goes with it
  const chosen = kind === 'send' ? findSkill(composer.draft.skill) : undefined
  if (kind === 'send') composer.draft.skill = null
  await afterSaves()
  chat.phase = 'reading'
  chat.t0 = performance.now()
  chat.tRead = chat.t0
  let turn: string
  try {
    if (ctl.signal.aborted) throw new DOMException('stopped', 'AbortError')
    const conversation = summaryOf(cur)
    const now = turnSettings()
    turn = await startTurn(
      kind === 'send'
        ? {
            conversation,
            settings: now,
            kind,
            question: $state.snapshot(cur.messages[at]!) as Msg,
            reply: a.id,
            skill: chosen?.id ?? null,
          }
        : kind === 'again'
          ? { conversation, settings: now, kind, asked: cur.messages[at]!.id, reply: a.id }
          : { conversation, settings: now, kind, reply: a.id },
    )
  } catch (e) {
    // not started: the page keeps what it showed, as it would a turn that failed
    if (ctl.signal.aborted) a.finish = 'aborted'
    else {
      a.finish = 'error'
      a.error = 'Error: ' + failure(e)
    }
    turnEnded(a)
    saveTurn(cur, kind === 'send' ? at : cur.messages.length - 1)
    return
  }
  void refreshConversations()
  // stopped while it started
  if (ctl.signal.aborted) void stopTurn(turn).catch(() => {})
  const end = await followTurn(turn, (event) => applyEvent(cur, a, event))
  if (!end) await savedReply(cur, a)
  turnEnded(a)
}

/**
 * A summary written by the server: with "compact", of everything before the last question, kept
 * on it; with "summary", of what comes before `message`, for a fork. Answers how it ended.
 */
async function summaryTurn(
  cur: Conv,
  signal: AbortSignal,
  kind: 'compact' | 'summary',
  message = '',
): Promise<TurnEnd> {
  await afterSaves()
  chat.phase = 'summarizing'
  let turn: string
  try {
    if (signal.aborted) return { type: 'end', stopped: true }
    const conversation = summaryOf(cur)
    const now = turnSettings()
    turn = await startTurn(
      kind === 'compact'
        ? { conversation, settings: now, kind }
        : { conversation, settings: now, kind, message },
    )
  } catch (e) {
    return { type: 'end', error: failure(e) }
  }
  if (signal.aborted) void stopTurn(turn).catch(() => {})
  const end = await followTurn(turn, (event) => applyEvent(cur, null, event))
  return end ?? { type: 'end', error: 'Nektar stopped while it summarized.' }
}

/** Follows the reply being written in `conv`, if one is, as when the page is opened again while
 * the server writes it. */
export async function joinTurn(conv: Conv) {
  if (chat.busy || !conv.messages.length) return
  const info = await runningTurn(conv.id).catch(() => undefined)
  if (chat.busy || store.cur !== conv) return
  const a = conv.messages.find((m) => m.id === info?.reply) ?? conv.messages.at(-1)!
  if (!info) {
    // ended after the conversation was read: as the server saved it
    if (a.finish === 'running') await savedReply(conv, a)
    return
  }
  // a summary being written writes no reply
  if (info.kind === 'compact' || info.kind === 'summary') return
  await followReply(conv, a, info.turn)
}

/** Follows turn `turn`, which writes reply `a` in `conv`, as the page's own. */
async function followReply(conv: Conv, a: Msg, turn: string) {
  chat.busy = true
  chat.replying = true
  chat.compactFailed = null
  chat.phase = 'reading'
  chat.t0 = performance.now()
  chat.tRead = chat.t0
  chat.tFirst = 0
  chat.tokens = 0
  chat.tAway = 0
  chat.awaySince = 0
  store.answering = conv
  const end = await followTurn(turn, (event) => applyEvent(conv, a, event))
  if (!end) await savedReply(conv, a)
  turnEnded(a)
}

/** Message `m` in `conv`, as the server put it there: on the shown branch, if it follows its end,
 * else beside it. */
function place(conv: Conv, m: Msg) {
  if ([...conv.messages, ...conv.branches].some((n) => n.id === m.id)) return
  if (conv.messages.at(-1)?.id === m.parent) conv.messages.push(m)
  else conv.branches.push(m)
}

/** Pictures made in the background are done: the note that says so is in conversation `id`, and
 * Nektar's look at them, `reply`, is written by turn `turn`, if there is one. The page shows
 * them where it has the conversation, and follows the look, from wherever it is. */
export async function noteArrived(id: string, note: Msg, reply?: Msg, turn?: string) {
  const here = [store.cur, store.answering].find((c) => c?.id === id) ?? null
  if (here) {
    place(here, note)
    if (reply) place(here, reply)
  }
  const shown = async () => {
    if (store.cur?.id !== id) return
    await markRead(id).catch(() => {})
  }
  await shown()
  void refreshConversations()
  if (!turn || !reply) return
  // the page's own reply ends first: the server waits for it
  for (let tries = 0; chat.busy && tries < 50; tries++) {
    await new Promise((resolve) => setTimeout(resolve, 100))
  }
  if (chat.busy) return
  const conv = here ?? (await getConversation(id).then(fromStored, () => null))
  const a = conv && [...conv.messages, ...conv.branches].find((m) => m.id === reply.id)
  if (!conv || !a) return
  await followReply(conv, a, turn)
  await shown()
  void refreshConversations()
}
