// How full the open conversation leaves the model's context, and which of its messages the
// model is still sent.
//
// A conversation is compacted by having the model summarize its older messages. The messages stay
// on screen and on disk; the summary is kept on the first message after the cut, and from then on
// the model is sent the summary in place of the messages before it.
//
// The server counts (crates/nektar-server/src/turns/context.rs), as it is what compacts: the
// page asks it, and draws what it answers.
import { untrack } from 'svelte'
import * as api from './api'
import { chat } from './turn-state.svelte'
import { whenSaved } from './convs.svelte'
import type { Conv, Msg } from './conv-types'
import { engine } from './engine.svelte'
import { COMPACT_AT, type ContextUse } from './server-types'
import { settings } from './settings.svelte'

export { COMPACT_AT } from './server-types'

/** How often the count is asked for while a reply is written, which the server saves every
 * second. */
const WHILE_WRITING = 2000

/** The server's last count, and what it is of. */
const counted = $state<{ conversation: string; model: string; use: ContextUse | null }>({
  conversation: '',
  model: '',
  use: null,
})

/** each count asked for, so that an answer overtaken by a later one is dropped */
let asked = 0

/** Asks the server how full `conv` leaves `model`'s context, once its changes are saved. */
async function count(conv: Conv, model: string) {
  const mine = ++asked
  const { id, promptId } = conv
  try {
    await whenSaved(id)
    const use = await api.contextUse(id, model, promptId)
    if (mine === asked) Object.assign(counted, { conversation: id, model, use })
  } catch {
    // the meter keeps what it shows; the next change asks again
  }
}

/**
 * Keeps the count that of the conversation `shown` gives, for the chosen model: asked for when
 * either changes, and every while as a reply is written. For a component that is always there.
 */
export function followContext(shown: () => Conv | null) {
  $effect(() => {
    const conv = shown()
    const model = settings.model
    if (!conv || !model) return
    // a change of any of these is a reason to count again: the messages shown, an edit of one,
    // the system prompt, a turn starting or ending, and the runner starting to answer
    void [
      conv.messages.length,
      conv.messages.at(-1)?.id,
      conv.updated,
      conv.promptId,
      chat.busy,
      engine.online,
    ]
    untrack(() => void count(conv, model))
    if (!chat.busy) return
    const timer = setInterval(() => void count(conv, model), WHILE_WRITING)
    return () => clearInterval(timer)
  })
}

/** How much of the model's context a conversation fills, and whether summarizing its earlier
 * messages could free some up. Nothing of it is known until the server has counted. */
export function contextUse(conv: Conv) {
  const mine = counted.conversation === conv.id && counted.model === settings.model
  const use = mine ? counted.use : null
  const size = use?.size ?? null
  const used = use?.used ?? 0
  const share = size ? Math.min(1, used / size) : 0
  return {
    size,
    used,
    share,
    full: share > COMPACT_AT,
    possible: !chat.busy && !!use?.can_compact,
  }
}

/** Where what is sent begins: the latest message holding a summary, or the first. The first
 * may hold one too, of messages deleted or left out of a fork. */
export function sentFrom(messages: Msg[]): number {
  for (let i = messages.length - 1; i > 0; i--) {
    if (messages[i]!.summary) return i
  }
  return 0
}
