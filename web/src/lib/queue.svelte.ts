// Messages written while Nektar answers: each waits in its branch's queue on the server, which
// sends them one at a time, each after the reply before it (crates/nektar-server/src/turns/
// queue.rs). The page shows the open chat's queue under the shown branch, and follows a queued
// message's reply when the turn before it says it has begun (chat.svelte.ts). A message that steers
// doesn't wait for the reply being written to end: its turn takes it up between its tool calls. An
// edited question can wait too: it is sent as a new version beside the question it edits.
import { catchUp, joinTurn } from './chat.svelte'
import { afterSaves, answeringHere, chat, turnSettings, turnStarted } from './turn-state.svelte'
import { keepCur, newConv, refreshConversations, store } from './convs.svelte'
import { summaryOf, known } from './conv-tree'
import type { Conv, Msg } from './conv-types'
import { attachmentId, composer } from './drafts.svelte'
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

export const queue = $state({
  /** the conversation whose queued messages these are */
  conv: '',
  /** its queued messages, every branch's, in the order they go */
  items: [] as QueuedMsg[],
  /** a question to edit again in place, with the text it had in the queue, and why it went
   * back there if it couldn't be queued */
  reopen: null as { id: string; text: string; error: string } | null,
})

const failure = (e: unknown) => (e instanceof Error ? e.message : String(e))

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

/** Reads the queued messages of the open chat, or of `id`, again. */
export async function loadQueue(id = store.cur?.id ?? '') {
  if (!id) {
    queue.conv = ''
    queue.items = []
    return
  }
  const items = await getQueue(id).catch(() => null)
  if (!items || (store.cur?.id ?? '') !== id) return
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
 * Queues what the user wrote in the open chat, after the shown branch's last message: the reply
 * being written, when Nektar answers here, which it then steers unless it is to `wait` for that
 * reply to end. With `edits`, it is a new version of that question. Answers why it couldn't, or
 * null.
 */
export async function enqueue(
  text: string,
  extra: Pick<Msg, 'images' | 'docs' | 'files'>,
  skill: string | null,
  { edits = null, wait = false }: { edits?: string | null; wait?: boolean } = {},
): Promise<string | null> {
  if (!settings.model) return 'Choose a model first.'
  const cur = store.cur ?? newConv()
  keepCur(extra.docs?.[0]?.name || text || 'Image')
  const ask: QueueAsk = {
    id: crypto.randomUUID(),
    after: cur.messages.at(-1)?.id ?? null,
    edits,
    steer: answeringHere() && !wait && !edits,
    content: text,
    ...extra,
    skill,
    settings: turnSettings(),
  }
  if (queue.conv !== cur.id) {
    queue.conv = cur.id
    queue.items = []
  }
  // shown at once, as the server will have it
  queue.items.push({ ...ask, conversation: cur.id, created: Date.now(), held: false, ahead: false })
  posting.add(ask.id)
  try {
    // the reply being written must be saved before a message can follow it
    if (answeringHere()) await turnStarted()
    await afterSaves()
    const saved = await postQueue(summaryOf(cur), ask)
    const at = queue.items.findIndex((q) => q.id === ask.id)
    // (gone: sent already, its reply followed)
    if (at >= 0) queue.items[at] = saved
  } catch (e) {
    dequeued(ask.id)
    return "Couldn't queue the message: " + failure(e)
  } finally {
    posting.delete(ask.id)
  }
  void refreshConversations()
  watchQueue()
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
  q.ahead = true
  await sendQueued(q.id).catch(() => {})
  watchQueue()
}

/** A held queue, the one after `after`, goes on; or is emptied. */
export async function resumeQueue(after: string | null, how: 'resume' | 'clear') {
  const conv = queue.conv
  if (!conv) return
  for (const q of queue.items) if (q.after === after) q.held = false
  if (how === 'clear') queue.items = queue.items.filter((q) => q.after !== after)
  await changeQueue(how, conv, after).catch(() => {})
  void refreshConversations()
  // the watch reads the queue again, and shows what the server sent from it
  if (how === 'resume') watchQueue()
  else await loadQueue()
}

let watching: ReturnType<typeof setInterval> | null = null
/** Queued messages of the open chat the server has sent that the page doesn't show yet, each
 * with the times it was looked for. */
const unseen = new Map<string, number>()
/** How many times a sent message is looked for: one another page removed never comes. */
const LOOKS = 10

/**
 * While the open chat has queued messages that will go, or sent ones the page doesn't show yet,
 * and the page follows no turn: looks for what the server began. The page follows a turn it
 * learns of from the turn before it, but not one begun by another page, a Send, a Resume, or
 * after a summary.
 */
export function watchQueue() {
  if (watching) return
  let looking = false
  watching = setInterval(() => {
    const cur = store.cur
    const waiting = queue.items.some((q) => !q.held || q.ahead)
    if (!cur || queue.conv !== cur.id || (!waiting && !unseen.size)) {
      clearInterval(watching!)
      watching = null
      unseen.clear()
      return
    }
    if (chat.busy || looking) return
    looking = true
    void look(cur).finally(() => (looking = false))
  }, 1000)
}

/** One look at the open chat `cur`: its queue read again, what left it shown, and the reply
 * being written followed. */
async function look(cur: Conv) {
  const before = queue.items.map((q) => q.id)
  await loadQueue(cur.id)
  for (const id of before) if (!queue.items.some((q) => q.id === id)) unseen.set(id, 0)
  if (unseen.size) await catchUp(cur)
  for (const [id, looks] of unseen) {
    if (known(cur, id) || looks + 1 >= LOOKS) unseen.delete(id)
    else unseen.set(id, looks + 1)
  }
  await joinTurn(cur)
}
