// What the message box's pickers read from what is typed: `:` and a shortcode start the emoji
// picker, `/` and a shortcut the picker of skills and + menu items (ComposerPickers.svelte).
// Plain functions, without the page, so they're tested in Node (pickers.test.ts).

/** The word being typed after a picker's character: where it is, and what it says so far. */
export interface Trigger {
  /** where the `:` or `/` is */
  start: number
  /** where the word ends: past the caret, when the caret is inside it */
  end: number
  /** what is typed between the character and the caret */
  query: string
}

/** A character a shortcode may have: emoji shortcodes are in lower case, as `+1` and
 * `thumbs_up`. An upper-case letter after a `:` is a smiley, as `:D` and `:P`, not a shortcode. */
const SHORTCODE_CHAR = /[a-z0-9_+-]/
/** A character a shortcut may have: as the server keeps them (store/aliases.rs), though typed in
 * either case. */
const SHORTCUT_CHAR = /[a-zA-Z0-9_-]/

/** What starts a shortcode or a shortcut: a `-` or `_` doesn't, so `:-)` stays as it is. */
const FIRST_CHAR = /[a-zA-Z0-9+]/

/**
 * The word after `mark` (`:` or `/`) that the caret is at, or null when it isn't at one. The mark
 * starts the text or a line, or follows a space: one inside a word, as in `12:30`, `http://` or
 * `and/or`, starts nothing. At least one character follows it before the caret.
 */
export function triggerAt(text: string, caret: number, mark: ':' | '/'): Trigger | null {
  const wordChar = mark === ':' ? SHORTCODE_CHAR : SHORTCUT_CHAR
  let start = caret
  while (start > 0 && wordChar.test(text[start - 1]!)) start--
  const query = text.slice(start, caret)
  start--
  if (start < 0 || text[start] !== mark) return null
  if (!query || !FIRST_CHAR.test(query[0]!)) return null
  const before = text[start - 1]
  if (before !== undefined && !/\s/.test(before)) return null
  let end = caret
  while (end < text.length && wordChar.test(text[end]!)) end++
  return { start, end, query }
}

/** The text with `trigger`'s mark and word replaced by `insert`; and where the caret goes, after
 * what was inserted. With nothing inserted, a space after the word goes too, so removing
 * `/web ` from `/web hello` leaves `hello`. */
export function replaceTrigger(
  text: string,
  trigger: Trigger,
  insert: string,
): { text: string; caret: number } {
  let end = trigger.end
  if (!insert && text[end] === ' ') end++
  return {
    text: text.slice(0, trigger.start) + insert + text.slice(end),
    caret: trigger.start + insert.length,
  }
}

/**
 * The items whose words match `query`, case aside: those one of whose words starts with the
 * query first, then those with it inside a word, each in the order given.
 */
export function ranked<T>(items: readonly T[], query: string, words: (item: T) => string[]): T[] {
  const needle = query.toLowerCase()
  const starting: T[] = []
  const inside: T[] = []
  for (const item of items) {
    const lower = words(item).map((word) => word.toLowerCase())
    if (lower.some((word) => word.startsWith(needle))) starting.push(item)
    else if (lower.some((word) => word.includes(needle))) inside.push(item)
  }
  return [...starting, ...inside]
}

/** A name's words, for matching: "Technical writing" is found by `/tech` and by `/wri`. */
export const nameWords = (name: string): string[] => name.trim().split(/\s+/)
