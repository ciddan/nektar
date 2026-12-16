// The chats in the order they were last viewed, for switching between them from the keyboard:
// Ctrl+Tab's switcher (ChatSwitcher.svelte) and the quick-open box (QuickOpen.svelte). Plain
// functions, without the page, so they're tested in Node (recent-chats.test.ts).
import { nameWords, ranked } from './pickers'

/** What these functions need of a chat. */
interface Chat {
  id: string
  title: string
}

/** The recent chats' ids with `id` viewed now: first, and no more than `kept` of them. The same
 * list when it is first already, so nothing changes. */
export function viewed(recent: readonly string[], id: string, kept: number): readonly string[] {
  if (recent[0] === id && recent.length <= kept) return recent
  return [id, ...recent.filter((other) => other !== id)].slice(0, kept)
}

/** The recent chats' ids without those of `ids`: chats put in the bin or deleted. The same list
 * when it has none of them. */
export function without(recent: readonly string[], ids: readonly string[]): readonly string[] {
  return recent.some((id) => ids.includes(id)) ? recent.filter((id) => !ids.includes(id)) : recent
}

/** The chats of `recent` that are listed, in its order: one in the bin, or deleted, isn't. */
export function recentOf<T extends Chat>(recent: readonly string[], chats: readonly T[]): T[] {
  const byId = new Map(chats.map((c) => [c.id, c]))
  return recent.map((id) => byId.get(id)).filter((c): c is T => !!c)
}

/** The recent chats first, as they were viewed, then the others as given (the list's order, by
 * activity). */
export function recentFirst<T extends Chat>(recent: readonly string[], chats: readonly T[]): T[] {
  const first = recentOf(recent, chats)
  const seen = new Set(first.map((c) => c.id))
  return [...first, ...chats.filter((c) => !seen.has(c.id))]
}

/** Where the switcher starts: on the chat viewed before the open one, which is first in its
 * list; on the first when the open one isn't in it (a new chat), so a tap goes back to it. With
 * `backwards` (Shift held), on the last. */
export function startAt(chats: readonly Chat[], openId: string | null, backwards: boolean) {
  if (backwards) return chats.length - 1
  return chats[0]?.id === openId ? Math.min(1, chats.length - 1) : 0
}

/** The place `by` rows on from `index`, round from the last to the first and back. */
export function step(index: number, by: number, length: number) {
  if (!length) return 0
  return (((index + by) % length) + length) % length
}

/**
 * The chats that match what is typed, case aside, as the quick-open box lists them: those whose
 * title matches first, then those whose project's name does (`path`: "Thesis / Chapter 1"); in
 * each, those with a word that starts with it before those with it inside a word, and otherwise
 * in the order given.
 */
export function matchChats<T extends Chat>(
  chats: readonly T[],
  query: string,
  path: (chat: T) => string,
): T[] {
  const typed = query.trim()
  if (!typed) return [...chats]
  const byTitle = ranked(chats, typed, (c) => [c.title, ...nameWords(c.title)])
  const found = new Set(byTitle.map((c) => c.id))
  const rest = chats.filter((c) => !found.has(c.id))
  const byPath = ranked(rest, typed, (c) => {
    const name = path(c)
    return name ? [name, ...nameWords(name.replaceAll('/', ' '))] : []
  })
  return [...byTitle, ...byPath]
}

/** A piece of a title or a path, as a row draws it: the first place the typed text is found is
 * marked. */
export interface Piece {
  text: string
  match: boolean
}

/** `text` in pieces, its first match of `query` (case aside) marked. */
export function marked(text: string, query: string): Piece[] {
  const typed = query.trim()
  const at = typed ? text.toLowerCase().indexOf(typed.toLowerCase()) : -1
  if (at < 0) return [{ text, match: false }]
  const end = at + typed.length
  return [
    { text: text.slice(0, at), match: false },
    { text: text.slice(at, end), match: true },
    { text: text.slice(end), match: false },
  ].filter((piece) => piece.text)
}
