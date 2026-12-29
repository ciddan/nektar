// A chat turn, run by the server: the page starts it, follows its events onto the conversation,
// and can stop it. The server builds the request, streams the reply, searches the web and loads
// skills, summarizes the older messages when the context is full, names a new conversation, and
// saves it all as it goes, whether or not a page follows. A message written while it answers is
// queued (queue.svelte.ts): it steers the reply, which its turn takes up between tool calls and
// goes on after in another reply, or the turn that ends says the server sent it next.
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
} from './convs.svelte'
import type { Conv, Msg, StoredConv } from './conv-types'
import { engine } from './engine.svelte'
import { getConversation, markRead } from './store-api'
import { loadJobs } from './jobs.svelte'
import { afterAllWrites } from './store-writes.svelte'
import { RequestError } from './http'
import {
  runningTurn,
  startTurn,
  stopTurn,
  turnEvents,
  type TurnEnd,
  type TurnEvent,
  type TurnNext,
} from './turns-api'
import { dequeued, enqueue, followSteered, loadQueue, queue, shownQueue } from './queue.svelte'
import { leftWriting, loadBegan, readBegan, startClock, tokenCame } from './turn-clock.svelte'
import type { TurnPhase } from './server-types'
import { settings } from './settings.svelte'
import { findSkill } from './skills.svelte'
import { composer } from './drafts.svelte'
import { playSession, speaking, unlock } from './speech-player.svelte'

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
  /** what the reply is written with, as its turn began: a message that steers it must be for the
   * same model and web search */
  writtenWith: null as { model: string; web: boolean } | null,
  /** why the earlier messages of a conversation couldn't be summarized when asked */
  compactFailed: null as { conv: string; message: string } | null,
})

/** What stops the turn the page is busy with, before the server has it. */
let abort: AbortController | null = null
/** Settles once the reply the page last asked for has started on the server, or couldn't: a
 * message queued after it needs it saved. */
let started: Promise<void> = Promise.resolve()
export const turnStarted = () => started

/** A turn begins: the page is busy with it, a reply's or only a summary's, and its clock runs.
 * Answers what stops it. */
function begin(replying: boolean): AbortController {
  chat.busy = true
  chat.replying = replying
  chat.writtenWith = null
  chat.compactFailed = null
  startClock()
  abort = new AbortController()
  return abort
}

/** The turn is over, and leaves the page in `phase`. */
function finish(phase: Phase) {
  chat.busy = false
  chat.preview = null
  chat.phase = phase
  abort = null
  store.answering = null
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
  const end = await summaryTurn(cur, begin(false).signal, 'summary', m.id)
  finish(end.summary ? 'idle' : end.stopped ? 'stopped' : 'error')
  if (end.summary) return end.summary
  throw new Error(end.stopped ? 'Stopped.' : (end.error ?? 'The model wrote nothing.'))
}

const failure = (e: unknown) => (e instanceof Error ? e.message : String(e))

/** Summarizes everything before the last question, to free up the open conversation's context.
 * The server writes the summary and keeps it on the question. */
export async function compactNow() {
  const cur = store.cur
  // with nothing to summarize, which the meter knows, the server refuses
  if (chat.busy || store.loading || !cur || !settings.model) return
  const ctl = begin(false)
  store.answering = cur
  const end = await summaryTurn(cur, ctl.signal, 'compact')
  const failed = end.summary || end.stopped || ctl.signal.aborted ? '' : (end.error ?? '')
  finish(failed ? 'error' : end.summary ? 'idle' : 'stopped')
  if (failed) chat.compactFailed = { conv: cur.id, message: failed }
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

/** Before a model's load ends: the wait for ComfyUI to be done with the GPU, then the load. */
const beforeLoaded = (phase: Phase) => phase === 'waiting' || phase === 'loading'

/** A phase the server names, as the page shows it, with the times the clock needs. */
function enterPhase(phase: TurnPhase) {
  // writing a tool call's arguments sends the page no text, so it counts as time away, as the tool
  // itself does: else the live speed would sink while a picture's prompt is written
  if (phase !== 'thinking' && phase !== 'writing') leftWriting()
  if (phase === 'loading') loadBegan()
  else if (beforeLoaded(chat.phase) && !beforeLoaded(phase)) readBegan()
  chat.phase = phase
}

/** The reply a turn writes: another once the user has steered it. */
interface Writing {
  reply: Msg
}

/** Reply `a` as the server has it at its start: what the page had of it may be part of what
 * follows. */
function startOver(a: Msg, reply: Msg) {
  for (const field of ['steps', 'sources', 'skills', 'error', 'stats', 'suggestions'] as const)
    delete a[field]
  Object.assign(a, reply)
}

/** The user steered the reply: it ends as it was saved, what they wrote follows it, and the turn
 * goes on in the reply after that. */
function steered(conv: Conv, into: Writing, event: Extract<TurnEvent, { type: 'steer' }>) {
  Object.assign(into.reply, event.ended)
  for (const m of event.messages) {
    dequeued(m.id)
    place(conv, m)
  }
  followSteered(event.ended.id, event.reply.id)
  place(conv, event.reply)
  into.reply = known(conv, event.reply.id)! // the reactive copy
  startOver(into.reply, event.reply)
  chat.preview = null
  startClock()
}

/** One of a turn's events, onto its conversation `conv` and the reply being written, if the turn
 * writes one. */
function applyEvent(conv: Conv, into: Writing | null, event: TurnEvent) {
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
    case 'next':
      void queuedStarted(event)
      return
  }
  if (!into) return
  const a = into.reply
  switch (event.type) {
    case 'start':
      chat.writtenWith = { model: event.model, web: event.web }
      startOver(a, event.reply)
      break
    case 'steer':
      steered(conv, into, event)
      break
    case 'reasoning':
      tokenCame()
      a.reasoning = (a.reasoning ?? '') + event.text
      break
    case 'content':
      tokenCame()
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
    case 'speech':
      // a page that opens the chat later finds the audio played already, or gone: quietly
      if (event.id) void playSession(a.id, event.id)
      else if (event.error) {
        speaking.error = event.error
        speaking.errorFor = a.id
      }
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
        if (finished || (e instanceof RequestError && e.status === 404)) return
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
  finish(a.finish === 'error' ? 'error' : a.finish === 'aborted' ? 'stopped' : 'idle')
  void refreshConversations()
  void loadJobs()
  // a stopped reply holds what was queued after it
  void loadQueue()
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
export const afterSaves = () =>
  Promise.race([afterAllWrites(), new Promise((resolve) => setTimeout(resolve, 3000))])

/**
 * A reply written by the server, in the open conversation: to its last question, new ("send")
 * or answered again beside the reply set aside ("again"); or the last reply going on
 * ("continue"). The page shows the reply at once, under the id it makes, and follows the turn.
 */
async function replyTurn(kind: 'send' | 'again' | 'continue') {
  const cur = store.cur!
  // the page may play audio from the click or key that sent it
  if (cur.speak) unlock()
  const ctl = begin(true)
  // the reply goes on in this conversation when another is opened
  store.answering = cur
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
  // the question, which a new reply follows
  const at = cur.messages.length - 2
  // the skill chosen in the open chat's draft, which goes with it
  const chosen = kind === 'send' ? findSkill(composer.draft.skill) : undefined
  if (kind === 'send') composer.draft.skill = null
  let markStarted!: () => void
  started = new Promise((resolve) => (markStarted = resolve))
  const turn = await startReply(kind, cur, a, at, ctl, chosen?.id ?? null).finally(markStarted)
  if (!turn) return
  void refreshConversations()
  // stopped while it started
  if (ctl.signal.aborted) void stopTurn(turn).catch(() => {})
  await followWriting(cur, a, turn)
}

/** Follows turn `turn`, which writes reply `a` in `conv`, to its end. */
async function followWriting(conv: Conv, a: Msg, turn: string) {
  const into: Writing = { reply: a }
  const end = await followTurn(turn, (event) => applyEvent(conv, into, event))
  if (!end) await savedReply(conv, into.reply)
  turnEnded(into.reply)
}

/** Has the server start `replyTurn`'s reply `a`, after the saves it reads the turn from; answers
 * the turn, or null when it didn't start (and the page has ended it as it should). */
async function startReply(
  kind: 'send' | 'again' | 'continue',
  cur: Conv,
  a: Msg,
  at: number,
  ctl: AbortController,
  chosen: string | null,
): Promise<string | null> {
  await afterSaves()
  chat.phase = 'reading'
  // the reply is timed from here: the saves aren't the model's time
  startClock()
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
            skill: chosen,
          }
        : kind === 'again'
          ? { conversation, settings: now, kind, asked: cur.messages[at]!.id, reply: a.id }
          : { conversation, settings: now, kind, reply: a.id },
    )
  } catch (e) {
    if (kind === 'send' && !ctl.signal.aborted && e instanceof RequestError && e.status === 409) {
      // Nektar answers elsewhere, as another page asked: the question waits in the queue
      if (await queueInstead(cur, at, chosen)) return null
    }
    // not started: the page keeps what it showed, as it would a turn that failed
    if (ctl.signal.aborted) a.finish = 'aborted'
    else {
      a.finish = 'error'
      a.error = 'Error: ' + failure(e)
    }
    turnEnded(a)
    saveTurn(cur, kind === 'send' ? at : cur.messages.length - 1)
    return null
  }
  return turn
}

/** The question at `at`, sent while Nektar answered elsewhere, queued in place of its reply.
 * False when it couldn't be: the question and its reply are as they were. */
async function queueInstead(cur: Conv, at: number, skill: string | null): Promise<boolean> {
  const [question, reply] = cur.messages.splice(at)
  finish('idle')
  const { content, images, docs, files } = $state.snapshot(question!) as Msg
  const why = await enqueue(content, { images, docs, files }, skill)
  if (!why) return true
  cur.messages.push(question!, reply!)
  return false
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
  if (chat.busy || (!conv.messages.length && !shownQueue().length)) return
  const info = await runningTurn(conv.id).catch(() => undefined)
  if (chat.busy || store.cur !== conv) return
  if (!info) {
    // ended after the conversation was read: as the server saved it
    const a = conv.messages.at(-1)
    if (a?.finish === 'running') await savedReply(conv, a)
    return
  }
  // a summary being written writes no reply
  if (info.kind === 'compact' || info.kind === 'summary') return
  // A queued message the server sent, which this page hasn't seen go. The server lists its turn
  // a moment before the question and reply are saved: they are read again until they are there.
  // The reply is followed only into its own message, never another in its place: from the one the
  // turn began with, as its events do.
  for (let tries = 0; !known(conv, info.first) && tries < 10; tries++) {
    if (tries) await new Promise((resolve) => setTimeout(resolve, 200))
    await catchUp(conv)
    if (chat.busy || store.cur !== conv) return
  }
  const a = known(conv, info.first)
  if (a) await followReply(conv, a, info.turn)
}

/** Message `id` of `conv`, on the shown branch or beside it. */
export const known = (conv: Conv, id: string) =>
  [...conv.messages, ...conv.branches].find((m) => m.id === id)

/** The messages the server has of `conv` that the page doesn't, put where they go: queued
 * messages it sent while the page followed no turn. */
export async function catchUp(conv: Conv) {
  const saved = await getConversation(conv.id).catch(() => null)
  if (saved) takeSaved(conv, saved)
}

/** The messages of `saved`, the server's copy of `conv`, that the page doesn't have, put where
 * they go. What the page has stays as it is. */
export function takeSaved(conv: Conv, saved: StoredConv) {
  const all = fromStored(saved)
  const missing = [...all.messages, ...all.branches].toSorted((m, n) => m.created - n.created)
  for (const m of missing) place(conv, m)
  for (const m of missing) dequeued(m.id)
}

/** A queued message was sent as turn `next.turn`, after the turn the page followed: the page
 * shows it, and follows its reply, from wherever it is. */
async function queuedStarted(next: TurnNext) {
  const edit = !!queue.items.find((q) => q.id === next.question.id)?.edits
  dequeued(next.question.id)
  // the turn before it ends first on this page
  for (let tries = 0; chat.busy && tries < 100; tries++) {
    await new Promise((resolve) => setTimeout(resolve, 20))
  }
  if (chat.busy) return
  const here = store.cur?.id === next.conversation ? store.cur : null
  if (here) {
    place(here, next.question, edit)
    place(here, next.reply)
  }
  void refreshConversations()
  const conv = here ?? (await getConversation(next.conversation).then(fromStored, () => null))
  const a = conv && [...conv.messages, ...conv.branches].find((m) => m.id === next.reply.id)
  if (!conv || !a || chat.busy) return
  await followReply(conv, a, next.turn)
}

/** Follows turn `turn`, which writes reply `a` in `conv`, as the page's own. */
async function followReply(conv: Conv, a: Msg, turn: string) {
  begin(true)
  chat.phase = 'reading'
  store.answering = conv
  // A conversation read from the server for this, not the open one, is made reactive as the
  // store takes it: the events go to that copy, which the page shows once it is opened. The
  // object read stays as it was.
  const shown = store.answering
  await followWriting(shown, known(shown, a.id) ?? a, turn)
}

/** Message `m` in `conv`, as the server put it there: on the shown branch, if it follows its end,
 * else beside it. A new version of a question on the shown branch, `edit` (a queued edit), is
 * shown in its place, as the server shows it. */
function place(conv: Conv, m: Msg, edit = false) {
  if ([...conv.messages, ...conv.branches].some((n) => n.id === m.id)) return
  const parent = m.parent ?? null
  if ((conv.messages.at(-1)?.id ?? null) === parent) return void conv.messages.push(m)
  const beside = edit ? conv.messages.findIndex((n) => (n.parent ?? null) === parent) : -1
  if (beside < 0) return void conv.branches.push(m)
  conv.branches.push(...conv.messages.splice(beside))
  conv.messages.push(m)
}

/** Pictures made in the background are done, or there is news of a training (training-watch.svelte.ts):
 * the note that says so is in conversation `id`, and Nektar's answer to it, `reply`, is written by turn `turn`, if there is one. The page shows
 * them where it has the conversation, and follows the answer, from wherever it is. */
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
