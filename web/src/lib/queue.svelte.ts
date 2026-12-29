// Messages written while Nektar answers: each waits in its branch's queue on the server, which
// sends them one at a time, each after the reply before it (crates/nektar-server/src/turns/
// queue.rs). The page shows the open chat's queue under the shown branch, and follows a queued
// message's reply when the turn before it says it has begun (chat.svelte.ts). A message that steers
// doesn't wait for the reply being written to end: its turn takes it up between its tool calls. An
// edited question can wait too: it is sent as a new version beside the question it edits.
import {
  afterSaves,
  answeringHere,
  answeringIn,
  chat,
  turnSettings,
  turnStarted,
} from './turn-state.svelte'
import { keepCur, newConv, refreshConversations, store } from './convs.svelte'
import { summaryOf } from './conv-tree'
import type { Conv, Msg } from './conv-types'
import { attachmentId, composer, say } from './drafts.svelte'
import { RequestError } from './http'
import { settings } from './settings.svelte'
import {
  changeQueue,
  getQueue,
  postQueue,
  removeQueued,
  sendQueued,
  steerQueued,
  type QueueAsk,
  type QueuedMsg,
} from './turns-api'
import { errorMessage, latest } from './util'

export const queue = $state({
  /** the conversation whose queued messages these are */
  conv: '',
  /** its queued messages, every branch's, in the order they go */
  items: [] as QueuedMsg[],
  /** a question to edit again in place, with the text it had in the queue, and why it went
   * back there if it couldn't be queued */
  reopen: null as { id: string; text: string; error: string } | null,
})

/** The open chat's queued messages on the shown branch: those following one of its messages,
 * or the chat's first. */
export function shownQueue(): QueuedMsg[] {
  const cur = store.cur
  if (!cur || queue.conv !== cur.id) return []
  const shown = new Set(cur.messages.map((m) => m.id))
  return queue.items.filter((q) => q.after === null || shown.has(q.after))
}

/** The reply being written in the open chat; none for a summary. */
const writing = () => (answeringHere() && chat.replying ? store.cur!.messages.at(-1) : undefined)

/** Whether the reply being written could take up `q`, if `q` asked it to: it follows that reply,
 * and is for the same model and web search. A chosen skill is loaded as a turn begins, and an
 * edit begins a branch of its own, so those wait. As the server has it (store/queue.rs). */
export function canSteer(q: QueuedMsg): boolean {
  const by = chat.writtenWith
  return (
    !!by &&
    q.after === writing()?.id &&
    !q.held &&
    !q.ahead &&
    !q.edits &&
    !q.skill &&
    q.settings.model === by.model &&
    q.settings.web === by.web
  )
}

/** The queued messages the reply being written takes up at its next step: those that steer, up
 * to the first it can't take. */
export function steering(): Set<string> {
  const after = writing()?.id
  const asking = shownQueue().filter((q) => q.steer && !q.edits && !q.held && q.after === after)
  const stop = asking.findIndex((q) => !canSteer(q))
  return new Set((stop < 0 ? asking : asking.slice(0, stop)).map((q) => q.id))
}

/** Whether `q` waits for the reply being written to end, steering or not. */
export const waitsForReply = (q: QueuedMsg) => !q.held && !q.ahead && q.after === writing()?.id

/** Has a queued message steer the reply being written, or wait for it to end. */
export async function setSteer(q: QueuedMsg, steer: boolean) {
  q.steer = steer
  try {
    await steerQueued(q.id, steer)
  } catch {
    // sent meanwhile, or gone: as the server has it
    await loadQueue()
  }
}

/** Reply `ended` was steered, and goes on as `reply`: what else was queued after it follows that
 * one, as on the server. */
export function followSteered(ended: string, reply: string) {
  for (const q of queue.items) if (q.after === ended) q.after = reply
}

/** What the user asked of queued messages that the server is still to hear of: they are shown so,
 * whatever it says of them meanwhile. */
const asking = new Set<{ of: Set<string>; as: Partial<QueuedMsg> }>()
const reads = latest()
/** How long the server has to hear of it, as long as a look at the queue has (queue-watch). */
const HEARD_WITHIN = 30_000

/** Has queued messages `of` be as the user asked, on the page at once and by `tell` on the
 * server. If it can't be, the next look at the queue shows them as they are there. */
async function tellServer(
  of: QueuedMsg[],
  as: Partial<QueuedMsg>,
  tell: (signal: AbortSignal) => Promise<void>,
) {
  for (const q of of) Object.assign(q, as)
  const asked = { of: new Set(of.map((q) => q.id)), as }
  asking.add(asked)
  // the queue as it was read before this no longer counts
  reads.next()
  const given = new AbortController()
  const late = setTimeout(() => given.abort(), HEARD_WITHIN)
  const failed: unknown = await tell(given.signal).then(
    () => null,
    (why) => why,
  )
  clearTimeout(late)
  asking.delete(asked)
  // (one the server refuses, as a message sent meanwhile, shows in the queue)
  if (!failed || failed instanceof RequestError) return
  say("Couldn't change the queue: Nektar didn't answer.")
  // (its watch reads it, and sees what was sent after all, but not while the page follows a turn)
  if (chat.busy) await loadQueue()
}

/** Reads the queued messages of the open chat, or of `id`, again. */
export async function loadQueue(id = store.cur?.id ?? '') {
  if (!id) {
    queue.conv = ''
    queue.items = []
    return
  }
  const newest = reads.next()
  const asked = [...asking]
  const items = await getQueue(id).catch(() => null)
  if (!items || !newest() || (store.cur?.id ?? '') !== id) return
  for (const q of items) for (const { of, as } of asked) if (of.has(q.id)) Object.assign(q, as)
  // those still on their way to the server stay, after what it has
  const sending = queue.conv === id ? queue.items.filter((q) => posting.has(q.id)) : []
  queue.conv = id
  queue.items = [...items, ...sending.filter((q) => !items.some((s) => s.id === q.id))]
}

/** The messages queued on this page that the server may not have yet. */
const posting = new Set<string>()

/** A queued message has been sent: it is no longer in the queue. */
export function dequeued(id: string) {
  queue.items = queue.items.filter((q) => q.id !== id)
}

/**
 * Queues what the user wrote in the open chat, or in `conv`, after the shown branch's last message: the reply
 * being written, when Nektar answers here, which it then steers unless it is to `wait` for that
 * reply to end. With `edits`, it is a new version of that question. Answers why it couldn't, or
 * null.
 */
export async function enqueue(
  text: string,
  extra: Pick<Msg, 'images' | 'docs' | 'files'>,
  skill: string | null,
  { edits = null, wait = false, conv }: { edits?: string | null; wait?: boolean; conv?: Conv } = {},
): Promise<string | null> {
  if (!settings.model) return 'Choose a model first.'
  const cur = conv ?? store.cur ?? newConv()
  keepCur(extra.docs?.[0]?.name || text || 'Image', cur)
  const ask: QueueAsk = {
    id: crypto.randomUUID(),
    after: cur.messages.at(-1)?.id ?? null,
    edits,
    steer: answeringIn(cur) && !wait && !edits,
    content: text,
    ...extra,
    skill,
    settings: turnSettings(),
  }
  // shown at once, as the server will have it, where its chat is the open one
  const shown = store.cur?.id === cur.id
  if (shown) {
    if (queue.conv !== cur.id) {
      queue.conv = cur.id
      queue.items = []
    }
    const kept = { conversation: cur.id, created: Date.now(), held: false, ahead: false }
    queue.items.push({ ...ask, ...kept })
  }
  posting.add(ask.id)
  try {
    // the reply being written must be saved before a message can follow it
    if (answeringIn(cur)) await turnStarted()
    await afterSaves()
    const saved = await postQueue(summaryOf(cur), ask)
    const at = queue.items.findIndex((q) => q.id === ask.id)
    // (gone: sent already, its reply followed)
    if (at >= 0) queue.items[at] = saved
    // its chat may have been opened since
    if (!shown) void loadQueue()
  } catch (e) {
    dequeued(ask.id)
    return "Couldn't queue the message: " + errorMessage(e)
  } finally {
    posting.delete(ask.id)
  }
  void refreshConversations()
  return null
}

/**
 * Queues question `m` of the open chat with `text` in its place, to be sent as a new version
 * beside it once Nektar is free, with what was attached to it and the skill chosen in the box.
 * When it can't be queued, `m` opens to edit again, saying why.
 */
export async function enqueueEdit(m: Msg, text: string) {
  const { images, docs, files } = $state.snapshot(m)
  const skill = composer.draft.skill
  composer.draft.skill = null
  const failed = await enqueue(text, { images, docs, files }, skill, { edits: m.id })
  if (!failed) return
  composer.draft.skill = skill
  queue.reopen = { id: m.id, text, error: failed }
}

/** Takes a queued message out; with `edit`, back to be changed: into the message box, or an edit
 * into its question's own box, where the shown branch has it. */
export async function unqueue(q: QueuedMsg, edit: boolean) {
  dequeued(q.id)
  let taken: QueuedMsg
  try {
    taken = await removeQueued(q.id)
  } catch {
    // sent meanwhile, or gone: as the server has it
    await loadQueue()
    return
  }
  void refreshConversations()
  if (!edit) return
  if (taken.edits && store.cur?.messages.some((m) => m.id === taken.edits)) {
    queue.reopen = { id: taken.edits, text: taken.content, error: '' }
    return
  }
  const draft = composer.draft
  draft.text = taken.content
  draft.skill = taken.skill
  const original = (name: string) => taken.files?.find((f) => f.name === name)
  const docs = taken.docs ?? []
  draft.docs = docs.map((d) => ({
    id: attachmentId(),
    name: d.name,
    state: 'ready',
    text: d.text,
    pages: d.pages ?? 0,
    images: [],
    note: '',
    original: original(d.name),
  }))
  // a document's scans went with the pictures: they are pictures now
  draft.images = (taken.images ?? []).map((hash, k) => ({
    id: attachmentId(),
    name: `Picture ${k + 1}`,
    hash,
  }))
}

/** Sends a queued message now: the reply being written takes it up at once, leaving what it is
 * doing; one it can't take stops the reply, whose queue then waits. */
export async function sendNow(q: QueuedMsg) {
  await tellServer([q], { ahead: true }, (signal) => sendQueued(q.id, signal))
}

/** A held queue, the one after `after`, goes on; or is emptied. */
export async function resumeQueue(after: string | null, how: 'resume' | 'clear') {
  const conv = queue.conv
  if (!conv) return
  const these = queue.items.filter((q) => q.after === after)
  if (how === 'clear') queue.items = queue.items.filter((q) => q.after !== after)
  await tellServer(these, { held: false }, (signal) => changeQueue(how, conv, after, signal))
  void refreshConversations()
  // (a queue that goes on is read again by its watch, queue-watch.svelte.ts)
  if (how === 'clear') await loadQueue()
}
