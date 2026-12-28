// Conversations, kept by Nektar's server (store-api.ts). The sidebar lists their summaries;
// only the open conversation, and those with changes still on their way to the server, hold
// their messages here. Each change is saved as it's made, in order, and one that fails stays
// queued until it can be saved (store-writes.svelte.ts).
//
// A conversation is a tree: a question sent again, or a reply written again, goes beside the old
// one, and each message names the one it follows. The page shows one branch, from the first
// message to the conversation's leaf: `messages` holds that branch, in order, and `branches` the
// messages of the others.
import type { UsedSkill } from './skills.svelte'
import { SvelteMap, SvelteSet } from 'svelte/reactivity'
import type { Source } from './markdown'
import { forgetDraft } from './drafts.svelte'
import { RequestError } from './http'
import { findPrompt } from './prompts.svelte'
import { without } from './recent-chats'
import { settings } from './settings.svelte'
import {
  binConversation,
  getConversation,
  getConversations,
  markRead,
  postFork,
  putConversation,
  putConversationProject,
  putMessage,
  putReasoningOpen,
  removeConversation,
  removeMessage,
  restoreConversation,
} from './store-api'
import type { Reasoning, Role, RoundEnd, Step } from './server-types'
import { afterWrites, hasWrites, queueWrite } from './store-writes.svelte'

export interface Stats {
  /** prompt tokens, from FLM's usage */
  prompt?: number
  /** the first round's prompt tokens: the conversation without the reply's own work. Null when
   * the runner didn't count it alone */
  first?: number | null
  /** of which FLM's prefix cache already had */
  cached?: number
  /** tokens the last round wrote: its prompt holds what the rounds before it wrote */
  last?: number | null
  /** tokens written, in all rounds; an estimate (approx) when the reply stopped before FLM's usage came */
  out?: number | null
  approx?: boolean
  /** seconds to the first token, a model load included */
  ttft?: number | null
  /** seconds nektar waited for the model to load, before the prompt was read */
  load?: number | null
  /** prompt tokens read per second, and tokens written per second */
  pps?: number | null
  tps?: number | null
  /** where the request began: the message holding the summary it was sent with, or 0 */
  from?: number
  /** how much the model reasoned: the level used, the one the chat asked for when the model
   * hasn't it, and on llama.cpp the budget when it cut the thinking short, or that the last
   * round had no room left to think */
  reasoning?: { level: Reasoning; asked?: Reasoning; budget?: number; skipped?: boolean }
  /** seconds the turn took, from its start to its end */
  took?: number
}

export type {
  CloneStep,
  DownloadStep,
  FoundPicture,
  ImageSearchStep,
  ImageStep,
  InstallStep,
  MapPlace,
  MapStep,
  ReadStep,
  RunStep,
  Step,
  ViewStep,
  WebStep,
} from './server-types'

export interface Doc {
  name: string
  pages?: number
  text: string
}

/** A file the user attached, its bytes unchanged, kept beside what the model is sent (the scaled
 * picture, the document's text) while "Running code" is on. */
export interface Original {
  hash: string
  mime: string
  size: number
}

/** An original as a message names it. */
export interface StoredFile extends Original {
  name: string
  /** where a reply's file was downloaded from, for its code */
  url?: string
}

/** A file deleted from a message on the Files page (store/files.rs): where it was, the chat
 * shows that it was. */
export interface DeletedFile {
  name?: string
  mime: string
  picture: boolean
}

export interface Msg {
  /** made by the page; `m<position>` for a message from before conversations were trees */
  id: string
  /** the message it follows, or null for a first message */
  parent: string | null
  /** when it was first saved, in milliseconds: siblings are in this order */
  created: number
  role: Role
  content: string
  reasoning?: string
  images?: string[]
  /** the originals of what was attached, never sent to the model; on a reply, the files the
   * code it ran wrote */
  files?: StoredFile[]
  docs?: Doc[]
  /** stop, length, aborted (stopped by the user), incomplete (the stream ended early), error,
   * full (no room for the next round), steered (the user wrote, and another reply goes on) */
  finish?: string
  error?: string
  stats?: Stats
  /** the Reasoning block open or closed, as the user left it */
  thinkOpen?: boolean
  steps?: Step[]
  /** where each round of tool calls ended in the reasoning, the text and the steps, so that the
   * page draws the work in the order it was done (turn-work.ts); none on a reply from before,
   * or once its text is edited */
  rounds?: RoundEnd[]
  sources?: Source[]
  /** On the first message kept when the conversation was compacted: what the messages before it
   * said. The model is sent this in their place. */
  summary?: string
  /** The skills loaded for this reply, as they were then: the model is sent them again with the
   * conversation's later turns, and after a summary in its system prompt. */
  skills?: UsedSkill[]
  /** when its text was last edited, in milliseconds */
  edited?: number
  /** On a reply, when the system prompt asks for them: what the user could send next, as the
   * model suggested after the reply. The page shows them under the latest reply. */
  suggestions?: string[]
  /** A note from Nektar, not the user: pictures made in the background are done ("picture"), or
   * there is news of LoRAs being trained ("training"). The model reads it; the page shows it as a
   * line of its own. */
  event?: 'picture' | 'training'
  /** the note's: the reply that asked for them, its step, and how it went */
  about?: string
  step?: number
  state?: 'ok' | 'err' | 'stopped'
  /** a training note's (crates/nektar-server/src/runpod/tell.rs): what it is about, in words for
   * the user, and why it came to that */
  what?: 'up' | 'checkpoint' | 'done' | 'failed' | 'stopped' | 'cap' | 'stuck' | 'over'
  said?: string
  why?: string
  /** AI Toolkit's own page on the pod that is up, and its password */
  toolkit?: { address: string; password: string }
  /** the approval whose cap is too low for all there is to train, or whose pod is stopped */
  rental?: string
  /** the training that is done, or at a checkpoint, whose files are shown */
  training?: string
  /** the one checkpoint the note tells of */
  checkpoint?: { run: number; step: number }
  /** how long its training still takes from there, and what that costs, in words */
  left?: string
  /** the files deleted from it, in the order they went */
  deleted?: DeletedFile[]
}

export interface ConvSummary {
  id: string
  title: string
  created: number
  updated: number
  promptId: string | null
  /** how much its model reasons; none kept: the default for new chats in Settings */
  reasoning?: Reasoning | null
  /** its replies are read aloud as they're written (speech-player.svelte.ts) */
  speak?: boolean | null
  /** its model is given the memories and may save some; none kept: as Settings has it */
  memories?: boolean | null
  /** the project it is in (projects.svelte.ts), if any */
  projectId?: string | null
  /** in the server's list: whether it has a draft (drafts.svelte.ts) */
  draft?: boolean
  /** in the server's list: something happened in it while no page showed it */
  unread?: boolean
  /** in the server's list: how many messages wait in its queues (queue.svelte.ts) */
  queued?: number
}

export interface Conv extends ConvSummary {
  /** the branch shown, from the first message to its last */
  messages: Msg[]
  /** the messages of the other branches */
  branches: Msg[]
}

/** A conversation as the server keeps it: every branch's messages, and the shown one's last. */
export interface StoredConv extends ConvSummary {
  leaf?: string | null
  messages: Msg[]
}

/** A new message, to follow the shown branch's last. */
export function newMsg(conv: Conv, fields: Pick<Msg, 'role' | 'content'> & Partial<Msg>): Msg {
  return {
    id: crypto.randomUUID(),
    parent: conv.messages.at(-1)?.id ?? null,
    created: Date.now(),
    ...fields,
  }
}

/** The branch to `leaf` out of all of a conversation's messages, and the others. Without a
 * leaf that is one of them, the branch to the newest message. */
function splitBranch(all: Msg[], leaf: string | null | undefined) {
  const byId = new Map(all.map((m) => [m.id, m]))
  const newest = all.reduce<Msg | undefined>(
    (n, m) => (!n || m.created >= n.created ? m : n),
    undefined,
  )
  let at = (leaf ? byId.get(leaf) : undefined) ?? newest
  const shown: Msg[] = []
  while (at && !shown.includes(at)) {
    shown.push(at)
    at = at.parent ? byId.get(at.parent) : undefined
  }
  shown.reverse()
  const on = new Set(shown)
  return { messages: shown, branches: all.filter((m) => !on.has(m)) }
}

/** The page's conversation from the server's. */
export function fromStored({ leaf, messages, ...summary }: StoredConv): Conv {
  return { ...summary, ...splitBranch(messages, leaf) }
}

export const store = $state({
  /** the server's list, for the sidebar: all, or those matching the search */
  convs: [] as ConvSummary[],
  /** the open conversation */
  cur: null as Conv | null,
  /** the conversation a reply is being written in, which may not be the open one, until the
   * reply is saved */
  answering: null as Conv | null,
  /** the sidebar's search */
  query: '',
  /** a conversation is being opened */
  loading: false,
  error: '',
})

/** Conversations changed here whose changes the server's list may not show yet, as they are
 * here, with how many of their writes are still on the way. */
const pending = new SvelteMap<string, Conv>()
const writing = new Map<string, number>()
/** Conversations put in the bin or deleted here that the server may still list. */
const gone = new SvelteSet<string>()

// Only the latest list and the latest conversation asked for are shown.
let listRequest = 0
let openRequest = 0

/** The conversation without its messages, as the server's list has it. */
export const summaryOf = ({
  id,
  title,
  created,
  updated,
  promptId,
  reasoning,
  speak,
  memories,
  projectId,
}: Conv): ConvSummary => ({
  id,
  title,
  created,
  updated,
  promptId,
  reasoning: reasoning ?? null,
  speak: speak ?? false,
  memories: memories ?? null,
  projectId: projectId ?? null,
})

/** With its shown branch: sent only when that changes, as the server moves it while it writes a
 * reply, and refuses it from the page meanwhile. */
const withLeaf = (conv: Conv) => ({ ...summaryOf(conv), leaf: conv.messages.at(-1)?.id ?? null })

/** The conversation has `query` in its title or a message, as the server's search finds it. */
function matches(conv: Conv, query: string): boolean {
  const q = query.toLowerCase()
  return (
    conv.title.toLowerCase().includes(q) ||
    [...conv.messages, ...conv.branches].some((m) => m.content.toLowerCase().includes(q))
  )
}

/** The sidebar's list: the server's, with this page's changes on top, newest first. The open
 * conversation, and the one being answered, are listed until the server has them, at the top. */
export function shownConversations(): ConvSummary[] {
  const listed = store.convs.filter((c) => !pending.has(c.id) && !gone.has(c.id))
  const changed = [...pending.values()].filter((c) => !gone.has(c.id) && matches(c, store.query))
  const shown = [...listed, ...changed].toSorted(
    (a, b) => b.updated - a.updated || a.id.localeCompare(b.id),
  )
  for (const conv of [store.answering, store.cur]) {
    if (conv && !shown.some((c) => c.id === conv.id) && matches(conv, store.query))
      shown.unshift(conv)
  }
  return shown
}

/** Reads the list again, with the sidebar's search, or `query` from now on. */
export async function refreshConversations(query = store.query) {
  const request = ++listRequest
  if (query !== store.query) store.convs = []
  store.query = query
  // the conversations whose writes are all done: the answer shows them as saved
  const saved = [...pending.keys()].filter((id) => !writing.get(id))
  try {
    const convs = await getConversations(query)
    if (request !== listRequest) return
    store.convs = convs
    store.error = ''
    for (const id of saved) {
      if (writing.get(id)) continue // changed again meanwhile
      pending.delete(id)
      writing.delete(id)
    }
  } catch {
    if (request === listRequest) store.error = 'Couldn’t load conversations.'
  }
}

/** A new chat, shown: in project `projectId`, or in none. */
export function newConv(projectId: string | null = null): Conv {
  openRequest++ // one being opened isn't wanted any more
  store.loading = false
  const now = Date.now()
  store.cur = {
    id: crypto.randomUUID(),
    title: 'New chat',
    created: now,
    updated: now,
    messages: [],
    branches: [],
    promptId: findPrompt(settings.promptId)?.id ?? null,
    reasoning: settings.reasoning,
    projectId,
  }
  return store.cur
}

/** The conversation is shown: what happened in it while it wasn't is read. */
function readNow(id: string) {
  const listed = store.convs.find((c) => c.id === id)
  if (!listed?.unread) return
  listed.unread = false
  void markRead(id).catch(() => {})
}

export async function openConv(id: string) {
  const request = ++openRequest
  store.loading = false
  if (store.cur?.id === id) return
  // the conversation as this page has it: with the reply being written, or changes not yet saved
  const here = store.answering?.id === id ? store.answering : pending.get(id)
  if (here) {
    store.cur = here
    readNow(id)
    return
  }
  store.loading = true
  readNow(id)
  try {
    const conv = fromStored(await getConversation(id))
    if (request === openRequest && !gone.has(id)) {
      store.cur = conv
      store.error = ''
    }
  } catch (error) {
    if (request !== openRequest) return
    // one deleted, or never saved, as an old address may name: a new chat in its place
    if (error instanceof RequestError && (error.status === 404 || error.status === 400)) newConv()
    else store.error = 'Couldn’t open the conversation.'
  } finally {
    if (request === openRequest) store.loading = false
  }
}

/** Each conversation's writes go to the server one after another, in order. */
const queueKey = (id: string) => 'conversation:' + id

/** Settles once the changes made to conversation `id` so far are saved, or given up on. */
export const whenSaved = (id: string) => afterWrites(queueKey(id))

/** Whether changes made here to conversation `id` are still on their way to the server. */
export const unsaved = (id: string) => hasWrites(queueKey(id))

/** Saves a change to `conv` with `write`; the sidebar shows the change until the list does. */
function save(conv: Conv, write: () => Promise<void>) {
  const id = conv.id
  pending.set(id, conv)
  writing.set(id, (writing.get(id) ?? 0) + 1)
  queueWrite(queueKey(id), {
    label: 'the conversation',
    async run() {
      await write()
      const left = writing.get(id)
      if (left === undefined) return // deleted meanwhile
      writing.set(id, left - 1)
      if (left === 1) void refreshConversations()
    },
  })
}

/** Saves the conversation's title and prompt, and with `leaf` its shown branch. */
const saveSummary = (conv: Conv, leaf = false) => {
  const summary = leaf ? withLeaf(conv) : summaryOf(conv)
  save(conv, () => putConversation(summary))
}

/** How much the open chat's model reasons: its own level, else the one new chats start with. */
export const chatLevel = (): Reasoning => store.cur?.reasoning ?? settings.reasoning

/** Sets the open chat's reasoning level, and the one new chats start with. */
export function chooseReasoning(level: Reasoning) {
  settings.reasoning = level
  const conv = store.cur
  if (!conv) return
  conv.reasoning = level
  // a new conversation is saved with its first turn
  if (conv.messages.length && !store.loading) saveSummary(conv)
}

/** Whether the open chat's replies are read aloud as they're written. */
export const chatSpeaks = (): boolean => store.cur?.speak ?? false

/** Has the open chat's replies read aloud, or not. */
export function chooseSpeak(on: boolean) {
  const conv = store.cur
  if (!conv) return
  conv.speak = on
  // a new conversation is saved with its first turn
  if (conv.messages.length && !store.loading) saveSummary(conv)
}

/** Whether the open chat's model is given the memories, and may save some. Settings can turn them
 * off for every chat. */
export const chatRemembers = (): boolean => settings.memories && (store.cur?.memories ?? true)

/** Turns the memories on or off for the open chat. */
export function chooseMemories(on: boolean) {
  const conv = store.cur
  if (!conv) return
  conv.memories = on
  // a new conversation is saved with its first turn
  if (conv.messages.length && !store.loading) saveSummary(conv)
}

export function choosePrompt(id: string | null) {
  const conv = store.cur
  if (!conv) return
  conv.promptId = id
  settings.promptId = id
  // a new conversation is saved with its first turn
  if (conv.messages.length && !store.loading) saveSummary(conv)
}

/** Renames a conversation: the open one, unless another is given. */
export function renameConversation(title: string, conv = store.cur) {
  const name = title.trim()
  if (!conv?.messages.length || !name || name === conv.title) return
  conv.title = name
  saveSummary(conv)
}

/** Renames a conversation from the list, open or not. */
export function renameListed(id: string, title: string) {
  const name = title.trim()
  if (!name) return
  if (store.cur?.id === id && store.cur.messages.length) return renameConversation(name)
  const copies = copiesOf(id)
  const listed = store.convs.find((c) => c.id === id)
  if (!listed || copies.every((c) => c.title === name)) return
  for (const copy of copies) copy.title = name
  const { created, updated, promptId, reasoning, projectId } = listed
  const summary = { id, title: name, created, updated, promptId, reasoning, projectId }
  queueWrite(queueKey(id), {
    label: 'the conversation’s name',
    run: () => putConversation(summary),
  })
}

/** Takes the server's copies of conversations it changed, not this page: files deleted from them
 * (files.svelte.ts). Their writes from here are done first (`whenSaved`). */
export async function reloadConversations(ids: string[]) {
  for (const id of ids) if (!writing.get(id)) pending.delete(id)
  const shown = store.cur
  if (!shown || !ids.includes(shown.id) || store.answering?.id === shown.id) return
  const conv = fromStored(await getConversation(shown.id))
  if (store.cur === shown) store.cur = conv
}

/** Chats put in the bin or deleted leave the chats to switch to (chat-switch.svelte.ts). */
function forgetViewed(ids: string[]) {
  const kept = without(settings.recentChats, ids)
  if (kept !== settings.recentChats) settings.recentChats = [...kept]
}

/** Puts a conversation in the bin, unless a reply is being written in it: it leaves the list at
 * once, and goes to the server after its writes still on the way, which it keeps. `then` runs
 * once the server has it. Answers whether it went. */
export function binConv(id: string, then?: () => Promise<void>): boolean {
  if (store.answering?.id === id) return false
  gone.add(id)
  forgetViewed([id])
  store.convs = store.convs.filter((c) => c.id !== id)
  if (store.cur?.id === id) newConv()
  queueWrite(queueKey(id), {
    label: 'the chat to the bin',
    async run() {
      await binConversation(id)
      await refreshConversations()
      gone.delete(id)
      await then?.()
    },
  })
  return true
}

/** Takes a conversation out of the bin, back into the list, as `summary` until the server's list
 * has it. `then` runs once the server has it back. */
export function restoreConv(summary: ConvSummary, then?: () => Promise<void>) {
  const id = summary.id
  gone.delete(id)
  if (!store.convs.some((c) => c.id === id)) store.convs = [...store.convs, summary]
  queueWrite(queueKey(id), {
    label: 'the chat out of the bin',
    async run() {
      await restoreConversation(id)
      await refreshConversations()
      await then?.()
    },
  })
}

/** Deletes a conversation for good, from the bin: what it still had to save is dropped. */
export function deleteConv(id: string) {
  if (store.answering?.id === id) return
  gone.add(id)
  forgetViewed([id])
  pending.delete(id)
  writing.delete(id)
  store.convs = store.convs.filter((c) => c.id !== id)
  forgetDraft(id)
  if (store.cur?.id === id) newConv()
  // in place of its writes not yet done
  queueWrite(
    queueKey(id),
    {
      label: 'the conversation deletion',
      async run() {
        await removeConversation(id)
        await refreshConversations()
        gone.delete(id)
      },
    },
    { replace: true },
  )
}

/** The writes to projects go one after another; a chat moved into one waits for it to be made. */
export const PROJECTS_QUEUE = 'projects'

/** Every copy of the conversation this page has: listed, open, being answered, being saved. */
const copiesOf = (id: string): ConvSummary[] =>
  [store.cur, store.answering, pending.get(id), ...store.convs].filter(
    (c): c is ConvSummary => c?.id === id,
  )

/** Puts a conversation in a project, or with null takes it out of its project. A new chat with
 * nothing in it yet is only changed here: its first turn saves it where it is. */
export function moveConversation(id: string, projectId: string | null) {
  const copies = copiesOf(id)
  if (!copies.length || copies.every((c) => (c.projectId ?? null) === projectId)) return
  for (const copy of copies) copy.projectId = projectId
  const saved = store.convs.some((c) => c.id === id) || pending.has(id)
  if (!saved && store.cur?.id === id && !store.cur.messages.length) return
  queueWrite(queueKey(id), {
    label: 'the chat’s project',
    async run() {
      await afterWrites(PROJECTS_QUEUE)
      await putConversationProject(id, projectId)
    },
  })
}

/** Puts conversations in the bin here at once, as `binConv` does, and then on the server with
 * `remove`, once their writes still on the way are done: deleting a project bins its chats. */
export function binConversations(ids: string[], remove: () => Promise<void>) {
  for (const id of ids) gone.add(id)
  forgetViewed(ids)
  store.convs = store.convs.filter((c) => !ids.includes(c.id))
  if (store.cur && ids.includes(store.cur.id)) newConv()
  queueWrite(PROJECTS_QUEUE, {
    label: 'the project deletion',
    async run() {
      await Promise.all(ids.map((id) => afterWrites(queueKey(id))))
      await remove()
      await refreshConversations()
      for (const id of ids) gone.delete(id)
    },
  })
}

/** Titles a new conversation after what started it. */
export function keepCur(firstText: string) {
  const conv = store.cur
  if (!conv || conv.messages.length) return
  conv.title = firstText.length > 42 ? firstText.slice(0, 40) + '...' : firstText || 'New chat'
}

/** Saves what a turn wrote: the shown branch's messages from position `start` on, and the
 * conversation itself, whose shown branch now ends with them. A write that fails goes on from the
 * message it stopped at. */
export function saveTurn(conv: Conv, start: number) {
  conv.updated = Date.now()
  const summary = withLeaf(conv)
  const messages = $state.snapshot(conv.messages.slice(start))
  let summarySaved = false
  let saved = 0
  save(conv, async () => {
    if (!summarySaved) {
      await putConversation(summary)
      summarySaved = true
    }
    for (; saved < messages.length; saved++) {
      await putMessage(conv.id, messages[saved]!)
    }
  })
}

/** Opens a conversation made elsewhere, such as one imported, and saves it whole. */
export function addConversation(conv: Conv) {
  openRequest++ // one being opened isn't wanted any more
  store.loading = false
  store.cur = conv
  saveTurn(store.cur, 0)
}

/** The messages beside each other: those following the same message, by its id ('' for first
 * messages), oldest first. */
export function siblingsByParent(conv: Conv): Map<string, Msg[]> {
  const byParent = new Map<string, Msg[]>()
  for (const m of [...conv.messages, ...conv.branches]) {
    const key = m.parent ?? ''
    byParent.set(key, [...(byParent.get(key) ?? []), m])
  }
  for (const siblings of byParent.values())
    siblings.sort((a, b) => a.created - b.created || a.id.localeCompare(b.id))
  return byParent
}

/** Shows the branch through `m`: to the newest message after it, or to it when none follows. */
export function showBranch(conv: Conv, m: Msg) {
  const all = [...conv.messages, ...conv.branches]
  const children = new Map<string, Msg[]>()
  for (const o of all) if (o.parent) children.set(o.parent, [...(children.get(o.parent) ?? []), o])
  let newest = m
  const under = [m]
  for (let o = under.pop(); o; o = under.pop()) {
    if (o.created > newest.created) newest = o
    under.push(...(children.get(o.id) ?? []))
  }
  Object.assign(conv, splitBranch(all, newest.id))
  saveSummary(conv, true)
}

/** Deletes one message, as the server does: the messages after it follow the one before it,
 * and those with no summary of their own take its summary of what came before. The shown
 * branch goes on through them, or ends at the one before it when it was the last. */
export function deleteMessage(conv: Conv, m: Msg) {
  const all = [...conv.messages, ...conv.branches]
  if (!all.includes(m)) return
  const leaf = conv.messages.at(-1)
  for (const child of all) {
    if (child.parent !== m.id) continue
    child.parent = m.parent
    if (m.summary && !child.summary) child.summary = m.summary
  }
  const kept = all.filter((o) => o !== m)
  // with no message before it, the server shows the newest, as the page does with no leaf
  const shown = leaf === m ? m.parent : leaf?.id
  Object.assign(conv, splitBranch(kept, shown))
  conv.updated = Date.now()
  save(conv, () => removeMessage(conv.id, m.id))
}

/** Saves a message's text, edited, in its place. Its pictures and documents stay. */
export function editMessage(conv: Conv, m: Msg, text: string) {
  if (!conv.messages.includes(m) || text === m.content) return
  m.content = text
  // the rounds' ends were where the text was: the edited text is the answer alone
  delete m.rounds
  m.edited = Date.now()
  conv.updated = m.edited
  const summary = summaryOf(conv)
  const message = $state.snapshot(m)
  // each a write of its own: a page left before the first is saved still sends the other
  save(conv, () => putConversation(summary))
  save(conv, () => putMessage(conv.id, message))
}

/** Starts a branch beside question `m`, with `text` in its place and its pictures and documents:
 * the shown branch ends with the new question, and the messages from `m` on become another
 * branch. Answers the new question, which is saved with its reply. */
export function branchQuestion(conv: Conv, m: Msg, text: string): Msg | undefined {
  const at = conv.messages.indexOf(m)
  if (at < 0 || m.role !== 'user') return
  conv.branches.push(...conv.messages.splice(at))
  const { images, docs, files, summary, deleted } = m
  const question = newMsg(conv, {
    role: 'user',
    content: text,
    images,
    docs,
    files,
    summary,
    deleted,
  })
  conv.messages.push(question)
  return question
}

/** Copies the shown branch into a new conversation, which opens: up to `m`, or from `m` on.
 * A copy from `m` starts with `summary` of the messages before it, or with none. The server
 * makes the copy once the changes to `conv` before it are saved. */
export function forkConversation(conv: Conv, m: Msg, mode: 'to' | 'from', summary?: string) {
  const at = conv.messages.indexOf(m)
  if (at < 0) return
  const kept = $state.snapshot(
    mode === 'to' ? conv.messages.slice(0, at + 1) : conv.messages.slice(at),
  ) as Msg[]
  const first = kept[0]!
  if (mode === 'from') {
    first.parent = null
    if (summary?.trim()) first.summary = summary
    else delete first.summary
  }
  const now = Date.now()
  const fork: Conv = {
    id: crypto.randomUUID(),
    title: `${conv.title} (fork)`,
    created: now,
    updated: now,
    promptId: conv.promptId,
    reasoning: conv.reasoning ?? null,
    speak: conv.speak ?? false,
    memories: conv.memories ?? null,
    // beside its original, as the server puts it
    projectId: conv.projectId ?? null,
    messages: kept,
    branches: [],
  }
  const request = {
    into: fork.id,
    title: fork.title,
    message: m.id,
    leaf: conv.messages.at(-1)?.id ?? null,
    mode,
    ...(mode === 'from' && summary?.trim() ? { summary } : {}),
  }
  const source = conv.id
  save(fork, async () => {
    await afterWrites(queueKey(source))
    try {
      await postFork(source, request)
    } catch (error) {
      // made already, when the answer to an earlier try was lost
      const made = await getConversation(fork.id).then(
        () => true,
        () => false,
      )
      if (!made) throw error
    }
  })
  openRequest++ // one being opened isn't wanted any more
  store.loading = false
  store.cur = fork
}

/** Sets the shown branch's last reply aside, as another branch, for one written again. */
export function setReplyAside(conv: Conv) {
  const reply = conv.messages.at(-1)
  if (reply?.role !== 'assistant') return
  conv.messages.pop()
  conv.branches.push(reply)
}

/** Keeps a reply's Reasoning block open or closed, as the reader left it. */
export function saveReasoningOpen(message: Msg, open: boolean) {
  const conv = store.cur
  if (!conv?.messages.includes(message)) return
  save(conv, () => putReasoningOpen(conv.id, message.id, open))
}
