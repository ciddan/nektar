// Switching chats from the keyboard. Ctrl+Tab (or Ctrl and the key above Tab, which browsers
// leave to the page) shows the chats last viewed, as an editor's tab switcher does
// (ChatSwitcher.svelte); Ctrl+Shift+P or Ctrl+K opens a box to find one by typing
// (QuickOpen.svelte). Which chats were viewed, and in what order, is kept with the settings, so
// it survives a reload and is the same in the desktop app and in a browser.
import { untrack } from 'svelte'
import { store, shownConversations } from './convs.svelte'
import type { ConvSummary } from './conv-types'
import { recentOf, viewed } from './recent-chats'
import { settings } from './settings.svelte'
import { getConversations } from './store-api'

/** On a Mac the quick-open box's keys are ⌘ ones, as Ctrl+Shift+O is ⌘⇧O. */
export const onMac = /Mac|iPhone|iPad/.test(navigator.platform)

/** What the hints call the key held with P or K. */
export const commandKey = onMac ? '⌘' : 'Ctrl'

/** The quick-open box is open. */
export const quickOpen = $state({ open: false })

/** The chat shown is viewed: it goes first among the recent ones. A new chat counts once it has
 * a message. Run in an effect. */
export function noteViewed() {
  const conv = store.cur
  if (!conv || !conv.messages.length) return
  const id = conv.id
  untrack(() => {
    const now = viewed(settings.recentChats, id, settings.recentKept)
    if (now !== settings.recentChats) settings.recentChats = [...now]
  })
}

/** The whole list, while the sidebar's shows only what its search finds. */
let whole = $state<ConvSummary[] | null>(null)

/** Every chat in the list, with this page's changes, as the sidebar shows them when it isn't
 * searching. A new chat with nothing in it isn't one yet. */
export function listedChats(): ConvSummary[] {
  const cur = store.cur
  if (!store.query.trim() || !whole) {
    return shownConversations().filter((c) => c.id !== cur?.id || cur.messages.length)
  }
  // the open chat as this page has it: it may be too new for the server's list
  const others = whole.filter((c) => c.id !== cur?.id)
  return cur?.messages.length ? [cur, ...others] : others
}

/** Fetches the whole list when the sidebar shows a search's results: before the switcher or the
 * box lists chats. */
export async function loadListedChats() {
  if (!store.query.trim()) {
    whole = null
    return
  }
  try {
    whole = await getConversations('')
  } catch {
    whole = null // the sidebar's list, then
  }
}

/** The chats viewed, most recent first, that are still listed. */
export const recentChats = (): ConvSummary[] => recentOf(settings.recentChats, listedChats())
