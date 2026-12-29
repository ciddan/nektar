// Looks for the replies to queued messages the page isn't told of. It follows a turn it learns of
// from the turn before it (chat.svelte.ts), but not one begun by another page, a Send, a Resume, or
// after a summary: while messages wait in the open chat's queue, and the page follows no turn, it
// asks the server each second what it began.
import { untrack } from 'svelte'
import { SvelteMap } from 'svelte/reactivity'
import { catchUp, joinTurn } from './chat.svelte'
import { known } from './conv-tree'
import type { Conv } from './conv-types'
import { store } from './convs.svelte'
import { loadQueue, queue } from './queue.svelte'
import { chat } from './turn-state.svelte'

const LOOK_EVERY = 1000
/** How long a look may take, but for the reply it finds, which is followed to its end: then it is
 * given up on, and the next one looks. */
const LOOK_FOR = 30_000

/** Queued messages of the open chat the server has sent that the page doesn't show yet, each
 * with the times it was looked for. */
const unseen = new SvelteMap<string, number>()
/** How many times a sent message is looked for: one another page removed never comes. */
const LOOKS = 10

/**
 * Looks while the open chat has queued messages that will go, or sent ones the page doesn't show
 * yet. For a component that is always there.
 */
export function watchQueue() {
  const waits = $derived(
    !!store.cur &&
      queue.conv === store.cur.id &&
      (unseen.size > 0 || queue.items.some((q) => !q.held || q.ahead)),
  )
  let looking: AbortController | null = null
  $effect(() => {
    if (!waits) {
      untrack(() => unseen.clear())
      return
    }
    const timer = setInterval(() => {
      const cur = store.cur
      if (!cur || chat.busy || looking) return
      const mine = new AbortController()
      looking = mine
      const over = () => {
        clearTimeout(late)
        mine.abort()
        if (looking === mine) looking = null
      }
      const late = setTimeout(over, LOOK_FOR)
      void look(cur, mine.signal).finally(over)
    }, LOOK_EVERY)
    return () => clearInterval(timer)
  })
}

/** One look at the open chat `cur`: its queue read again, what left it shown, and the reply
 * being written followed. `signal` gives up on it. */
async function look(cur: Conv, signal: AbortSignal) {
  const before = queue.items.map((q) => q.id)
  await loadQueue(cur.id)
  // (another chat is open now, and the queue is that one's)
  if (store.cur !== cur || signal.aborted) return
  for (const id of before) if (!queue.items.some((q) => q.id === id)) unseen.set(id, 0)
  if (unseen.size) await catchUp(cur)
  for (const [id, looks] of unseen) {
    if (known(cur, id) || looks + 1 >= LOOKS) unseen.delete(id)
    else unseen.set(id, looks + 1)
  }
  await joinTurn(cur, signal)
}
