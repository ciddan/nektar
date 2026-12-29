// The message being written in each chat, its draft: the text, the skill chosen for it, and the
// pictures and documents attached. Nektar's server keeps it until it is sent, so it is still
// there after a reload, and on another device. The composer shows the open chat's draft.
//
// The new chat, which has no conversation until its first message, keeps its draft under `new`.
// Each draft this page holds saves itself half a second after it last changed; leaving a chat
// saves its draft at once. An empty draft is deleted, which is how sending one deletes it.
import { untrack } from 'svelte'
import { SvelteMap } from 'svelte/reactivity'
import type { Conv, Original } from './conv-types'
import { getDraft, putDraft, removeDraft, type StoredDraft } from './store-api'
import { afterWrites, queueWrite } from './store-writes.svelte'

export interface PendingImage {
  id: number
  name: string
  /** the hash of the scaled JPEG in the store */
  hash: string
  original?: Original
}

export interface PendingDoc {
  id: number
  name: string
  state: 'reading' | 'ready' | 'failed'
  text: string
  pages: number
  /** scanned pages, as pictures */
  images: string[]
  /** the reader's note, or why the file could not be read */
  note: string
  original?: Original
}

export interface Draft {
  /** the conversation's id, or NEW_CHAT */
  key: string
  text: string
  /** the skill chosen for the message; null: the model chooses */
  skill: string | null
  images: PendingImage[]
  docs: PendingDoc[]
  /** pictures still being read */
  readingImages: number
}

const NEW_CHAT = 'new'
const SAVE_AFTER = 500

/** The draft a conversation keeps its message in: one not yet sent to has none of its own. */
export const draftKey = (conv: Conv | null) =>
  conv && (conv.messages.length || conv.branches.length) ? conv.id : NEW_CHAT

let nextId = 1
/** An id for an attachment in a draft, for its chip. */
export const attachmentId = () => nextId++

function blank(key: string): Draft {
  return { key, text: '', skill: null, images: [], docs: [], readingImages: 0 }
}

export const composer = $state({
  /** the open chat's draft, which the composer shows and edits; none, with no key, until one is
   * opened */
  draft: blank(''),
  /** what was last said about a message, for three seconds, in the line under the box */
  said: '',
})

/** Says `message` in the line under the message box. */
export function say(message: string) {
  composer.said = message
  setTimeout(() => {
    if (composer.said === message) composer.said = ''
  }, 3000)
}

/** The drafts this page holds, each with what stops its saving. Only the open one, and those
 * still reading an attachment, are kept: another is read from the server when it is opened. */
const held = new Map<string, { draft: Draft; stop: () => void }>()
/** The draft as last sent to the server, or read from it, by key. */
const saved = new Map<string, string>()
/** Whether each chat this page has touched has a draft, newer than the server's list. */
const hasDrafts = new SvelteMap<string, boolean>()

/** What the server keeps of a draft: documents still being read are not kept. */
function stored(draft: Draft): StoredDraft {
  return {
    text: draft.text,
    skill: draft.skill,
    images: draft.images.map(({ name, hash, original }) => ({ name, hash, original })),
    docs: draft.docs
      .filter((d) => d.state === 'ready')
      .map(({ name, text, pages, images, note, original }) => ({
        name,
        text,
        pages,
        images,
        note,
        original,
      })),
  }
}

const isEmpty = (draft: StoredDraft) =>
  !draft.text.trim() && !draft.images.length && !draft.docs.length

/** A draft as the server would have it: an empty one, whatever skill it has, as none. */
const bodyOf = (draft: StoredDraft) => (isEmpty(draft) ? '' : JSON.stringify(draft))

const queueKey = (key: string) => 'draft:' + key

/** Saves the draft under `key`, unless the server has it so already. */
function save(key: string, draft: StoredDraft, delay = SAVE_AFTER) {
  const body = bodyOf(draft)
  if (saved.get(key) === body) return
  saved.set(key, body)
  hasDrafts.set(key, !isEmpty(draft))
  queueWrite(
    queueKey(key),
    {
      label: 'the draft',
      run: () => (isEmpty(draft) ? removeDraft(key) : putDraft(key, draft)),
    },
    { delay, replace: true },
  )
}

/** Holds `draft`, saving it whenever it changes. */
function hold(draft: Draft) {
  const stop = $effect.root(() => {
    $effect(() => {
      const now = stored(draft)
      untrack(() => save(draft.key, now))
    })
  })
  held.set(draft.key, { draft, stop })
}

function release(key: string) {
  held.get(key)?.stop()
  held.delete(key)
}

const busy = (draft: Draft) =>
  draft.readingImages > 0 || draft.docs.some((d) => d.state === 'reading')

/** Shows the draft of `key` in the composer, saving the one left at once. */
export function openDraft(key: string) {
  const left = composer.draft
  if (left.key === key) return
  // unless it has none to save: before the first, or its chat deleted
  if (held.has(left.key)) {
    save(left.key, stored(left), 0)
    if (!busy(left)) release(left.key)
  }

  const kept = held.get(key)
  if (kept) {
    composer.draft = kept.draft
    return
  }
  // the reactive copy, which reading the server's draft fills in
  composer.draft = blank(key)
  const draft = composer.draft
  saved.set(key, '')
  hold(draft)
  void load(draft)
}

/** Fills in a draft just opened with the server's, unless the user has begun writing in it. */
async function load(draft: Draft) {
  const untouched = bodyOf(stored(draft))
  let found: StoredDraft | null
  try {
    // after this page's own saves of it, which may be on their way still
    await afterWrites(queueKey(draft.key))
    found = await getDraft(draft.key)
  } catch {
    return // the composer stays empty; what is written in it is saved as usual
  }
  if (bodyOf(stored(draft)) !== untouched || held.get(draft.key)?.draft !== draft) return
  if (!found) {
    hasDrafts.set(draft.key, false)
    return
  }
  draft.text = found.text
  draft.skill = found.skill
  draft.images = found.images.map((image) => ({ ...image, id: attachmentId() }))
  draft.docs = found.docs.map((doc) => ({ ...doc, id: attachmentId(), state: 'ready' }))
  // as the server has it, so it isn't saved back
  saved.set(draft.key, bodyOf(stored(draft)))
  hasDrafts.set(draft.key, true)
}

/** Saves the open draft now, as after sending it. */
export const saveDraftNow = () => save(composer.draft.key, stored(composer.draft), 0)

/** A conversation deleted: its draft goes with it, on the server, and here. */
export function forgetDraft(key: string) {
  release(key)
  saved.delete(key)
  hasDrafts.set(key, false)
  // in place of a save not yet sent; the server deletes the draft with the conversation
  queueWrite(queueKey(key), { label: 'the draft', run: async () => {} }, { replace: true })
}

/** Whether a chat in the sidebar has a draft: as this page last saw it, else as the list says. */
export const hasDraft = (conv: { id: string; draft?: boolean }) =>
  hasDrafts.get(conv.id) ?? conv.draft ?? false
