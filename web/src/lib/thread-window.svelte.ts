// The open chat's messages that are drawn (Chat.svelte): a run of them, not all of them, so that
// a chat of hundreds of long replies opens at once and scrolls lightly. Drawing every message
// made a page of tens of thousands of elements, slow to lay out at every change.
//
// A chat opens with its newest messages drawn. Coming near the top of what is drawn draws older
// ones above it, a batch at a time, and near the bottom newer ones, after a jump back to an older
// message; the thread keeps what the reader reads in place meanwhile (follow-end.svelte.ts).
// Once many are drawn, those far from what is on screen go again.
import { tick } from 'svelte'
import { store } from './convs.svelte'

/** how many messages a chat opens with, its newest */
export const FIRST = 16
/** how many more come at a time, older or newer */
export const BATCH = 12
/** how many may be drawn before those far off screen go */
export const MOST = 60
/** how many messages before one jumped to are drawn with it */
const BEFORE = 4

/** How near the top or the bottom of what is drawn, in screens, draws more; and how far off
 * screen, in screens, a message must be to go. Further than near, so that a message gone isn't
 * drawn again at once. */
const NEAR = 1.5
const FAR = 2.5

/** The drawn messages: their positions in the chat's shown branch, from `start` to `end`. */
export class ThreadWindow {
  /** the chat they are of: another one opens with its newest drawn */
  conv: string | undefined = $state()
  start = $state(0)
  /** one past the last drawn; null for up to the newest, whatever comes after */
  end: number | null = $state(null)
  /** stops the thread following its end, before a jump away from it (Chat.svelte's) */
  letGo: () => void = () => {}

  /** The drawn messages of chat `conv`, which has `total`, as [first, one past the last]. */
  range(conv: string | undefined, total: number): [number, number] {
    if (conv !== this.conv) return [Math.max(0, total - FIRST), total]
    // at least the newest few, should the chat have become shorter than where the run starts
    const start = Math.min(this.start, Math.max(0, total - FIRST))
    const end = this.end === null ? total : Math.min(Math.max(this.end, start), total)
    return [start, end]
  }

  /** whether the newest message is drawn, and what comes after it will be */
  atEnd(conv: string | undefined, total: number) {
    return conv !== this.conv || this.end === null || this.end >= total
  }

  /** The newest messages, as when the chat opens. */
  showEnd(conv: string | undefined, total: number) {
    this.conv = conv
    this.start = Math.max(0, total - FIRST)
    this.end = null
  }

  /** Message `index` and those around it, for a jump to it. */
  showAround(conv: string | undefined, index: number, total: number) {
    this.conv = conv
    this.start = Math.max(0, Math.min(index - BEFORE, total - FIRST))
    const end = this.start + FIRST
    this.end = end >= total ? null : end
  }

  /** A batch of older messages too; false when the first is drawn already. */
  older() {
    if (this.start === 0) return false
    this.start = Math.max(0, this.start - BATCH)
    return true
  }

  /** A batch of newer messages too; false when the newest is drawn already. */
  newer(total: number) {
    if (this.end === null) return false
    this.end = this.end + BATCH >= total ? null : this.end + BATCH
    return true
  }

  /** The first `count` drawn go. */
  dropFirst(count: number) {
    this.start += count
  }

  /** The last `count` drawn go, of a chat that has `total`. */
  dropLast(count: number, total: number) {
    const [, end] = this.range(this.conv, total)
    this.end = end - count
  }
}

export const threadWindow = new ThreadWindow()

/** Where the thread is scrolled, in pixels from the top of what it holds. */
export interface View {
  top: number
  /** the screen's height */
  height: number
  /** the height of everything drawn */
  total: number
}

/** Where a drawn message is, in pixels from the top of what the thread holds. */
export interface Placed {
  top: number
  bottom: number
}

export type Step = 'older' | 'newer' | { dropFirst: number } | { dropLast: number } | null

/** What the thread draws next, from where it is scrolled: more above or below when near the top
 * or the bottom of what is drawn and there are more; else, when more than MOST are drawn, those
 * far off screen at one end go; else nothing. */
export function nextStep(
  view: View,
  drawn: Placed[],
  more: { older: boolean; newer: boolean },
): Step {
  const near = NEAR * view.height
  if (more.older && view.top < near) return 'older'
  if (more.newer && view.total - (view.top + view.height) < near) return 'newer'
  const extra = drawn.length - MOST
  if (extra <= 0) return null
  const far = FAR * view.height
  if (drawn[drawn.length - extra]!.top > view.top + view.height + far) return { dropLast: extra }
  if (drawn[extra - 1]!.bottom < view.top - far) return { dropFirst: extra }
  return null
}

/** Message `id` of the open chat on the page, drawn first if it isn't, with those around it.
 * Null for one not in the shown branch. */
export async function drawMessage(id: string): Promise<HTMLElement | null> {
  const conv = store.cur
  const index = conv?.messages.findIndex((m) => m.id === id) ?? -1
  if (!conv || index < 0) return document.getElementById(`msg-${id}`)
  const total = conv.messages.length
  const [start, end] = threadWindow.range(conv.id, total)
  if (index < start || index >= end) {
    threadWindow.showAround(conv.id, index, total)
    await tick()
  }
  return document.getElementById(`msg-${id}`)
}

/** Scrolls the thread to `find()`'s element of message `id` (the message's by default), drawn
 * first if it isn't: smoothly when it was, at once when it had to be drawn. */
export async function scrollToMessage(
  id: string,
  find: () => Element | null = () => document.getElementById(`msg-${id}`),
): Promise<Element | null> {
  const drawn = !!document.getElementById(`msg-${id}`)
  threadWindow.letGo()
  if (!(await drawMessage(id))) return null
  const at = find()
  const still = !drawn || matchMedia('(prefers-reduced-motion: reduce)').matches
  at?.scrollIntoView({ behavior: still ? 'auto' : 'smooth', block: 'center' })
  return at
}
