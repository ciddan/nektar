// The views, named by the address's hash. The chat's address also names the open conversation,
// once it has messages: `#chat/<id>`. A bare `#chat` is a new chat. Settings' names the section
// open in its drawer, if one is: `#settings/<id>`.
import { newConv, openConv, store } from './convs.svelte'

const VIEWS = [
  'chat',
  'files',
  'prompts',
  'skills',
  'documents',
  'models',
  'monitor',
  'settings',
] as const
export type View = (typeof VIEWS)[number]

/** The view the address names, and for the chat the conversation, for Settings the section, if
 * it names one. */
function fromHash(): { view: View; conversation: string | null; section: string | null } {
  const [name = '', ...rest] = location.hash.slice(1).split('/')
  const view = VIEWS.find((v) => v === name) ?? 'chat'
  const id = decodeURIComponent(rest.join('/'))
  return {
    view,
    conversation: view === 'chat' && id ? id : null,
    section: view === 'settings' && id ? id : null,
  }
}

const first = fromHash()
export const route = $state({ view: first.view, section: first.section })

/** Shows a view. The chat's address is written for its conversation (`showChatInAddress`). */
export function go(view: View) {
  route.view = view
  route.section = null
  if (view !== 'chat' && location.hash !== '#' + view) history.replaceState(null, '', '#' + view)
}

/** Opens one of Settings' sections in its drawer, as a step Back closes. */
export function openSection(id: string) {
  history.pushState({ section: id }, '', '#settings/' + encodeURIComponent(id))
  route.section = id
}

/** Closes Settings' drawer: a step back when opening it was one, so Forward opens it again. */
export function closeSection() {
  if (history.state?.section === route.section) {
    history.back()
    return
  }
  history.replaceState(null, '', '#settings')
  route.section = null
}

/** Starts a new chat, and shows it: loose, or in a project from that project's own +. */
export function startNewChat(projectId: string | null = null) {
  newConv(projectId)
  go('chat')
}

/** Shows what the address names: its view, and in the chat its conversation, or a new chat. */
export function followAddress() {
  const { view, conversation, section } = fromHash()
  route.view = view
  route.section = section
  if (view !== 'chat') return
  if (conversation) {
    if (store.cur?.id !== conversation) void openConv(conversation)
  } else if (store.loading || store.cur?.messages.length) {
    newConv()
  }
}

/** Shows a conversation, as following a link to it does: settles once it is open, or couldn't be. */
export async function goToChat(id: string) {
  const hash = '#chat/' + encodeURIComponent(id)
  if (location.hash !== hash) history.pushState(null, '', hash)
  route.view = 'chat'
  route.section = null
  await openConv(id)
}

/** The chat's address for a conversation: a new one, without messages yet, has none of its own. */
const chatHash = (conv: { id: string; messages: unknown[] }) =>
  conv.messages.length ? '#chat/' + encodeURIComponent(conv.id) : '#chat'

/** The address last written or followed for the open conversation, and that conversation. */
let shownHash = ''
let shownId = ''

/** Puts the open conversation in the address. Run in an effect: it reads what it depends on.
 * Another conversation opened from the one the address shows is a step back can return from;
 * the same conversation, now with its first message, or one opened in place of an address that
 * named something else (a conversation that couldn't be opened, another view), takes its place. */
export function showChatInAddress() {
  const conv = store.cur
  if (route.view !== 'chat' || !conv || store.loading) return
  const hash = chatHash(conv)
  if (location.hash !== hash) {
    const step = location.hash === shownHash && conv.id !== shownId
    if (step) history.pushState(null, '', hash)
    else history.replaceState(null, '', hash)
  }
  shownHash = hash
  shownId = conv.id
}

addEventListener('hashchange', followAddress)
