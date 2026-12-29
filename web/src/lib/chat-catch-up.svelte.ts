// The open chat, caught up with the server when the page comes back in front (views/Chat.svelte):
// another page, or the phone, may have added to it meanwhile, or be having a reply written in it.
// A page still showing the older thread would have its next question follow a message that is no
// longer the chat's last, and so start a branch beside what was added, without saying so.
//
// Only while this page is idle in the chat (chat-catch-up.ts), and only by adding: the messages
// the page has stay as they are, and so do the draft, a question being changed, and the reader's
// place in the thread.
import { tick } from 'svelte'
import { joinTurn, takeSaved } from './chat.svelte'
import { chat } from './turn-state.svelte'
import { mayCatchUp, readsElsewhere, type Reader } from './chat-catch-up'
import { store, unsaved } from './convs.svelte'
import type { Conv } from './conv-types'
import { loadQueue, queue, watchQueue } from './queue.svelte'
import { getConversation } from './store-api'

/** While `still`, what was caught up is being drawn for a reader who is elsewhere in the thread,
 * and the thread doesn't move: Chat.svelte, which brings a new question to its top, leaves it. */
export const arrival = { still: false }

const idleIn = (conv: Conv) =>
  mayCatchUp({
    messages: conv.messages.length,
    loading: store.loading,
    // a summary for a fork is written in the open chat too, under no conversation's name
    answering: chat.busy && (!store.answering || store.answering.id === conv.id),
    queued: queue.conv === conv.id ? queue.items.length : 0,
    unsaved: unsaved(conv.id),
  })

/** What of `conv` changes whenever the page works on it: a message added, deleted or edited. */
const stateOf = (conv: Conv) => `${conv.updated} ${conv.messages.length} ${conv.branches.length}`

/** one is under way: the window's focus and the page being shown again often come together */
let underWay = false

/**
 * Catches the open chat up with the server, if the page is idle in it: the messages added
 * elsewhere are shown, with what is queued there, and a reply being written is followed.
 * `reader` says where the reader is in the thread as the messages arrive.
 */
export async function catchUpOpenChat(reader: () => Reader) {
  const conv = store.cur
  if (underWay || !conv || !idleIn(conv)) return
  underWay = true
  const before = stateOf(conv)
  try {
    const saved = await getConversation(conv.id).catch(() => null)
    // the page may have worked on the chat meanwhile: what it has is the newer then, and a
    // message it deleted would come back from the server's older copy
    if (!saved || store.cur !== conv || !idleIn(conv) || stateOf(conv) !== before) return
    arrival.still = readsElsewhere(reader())
    takeSaved(conv, saved)
    // drawn, and placed in the thread or left where they are, before anything else arrives
    await tick()
  } finally {
    arrival.still = false
    underWay = false
  }
  void loadQueue(conv.id).then(watchQueue)
  await joinTurn(conv)
}
