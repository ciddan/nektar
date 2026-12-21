// Finding text in the open chat (FindBar.svelte): what a message shows as its text, where a
// query occurs in it, and the same on the page, as ranges to highlight.
//
// Only some of a long chat's messages are drawn (thread-window.svelte.ts), so a search can't
// read the page alone: it renders each message's Markdown off the page, as Markdown.svelte does,
// and counts there. The page's own text is then searched the same way, message by message, to
// highlight and go to what was counted. Both read the text of the same HTML with `textRuns`, so
// that the k-th match of a message off the page is its k-th on it.
import type { Msg } from './convs.svelte'
import { segments } from './markdown'
import { turnParts } from './turn-work'
import { esc } from './util'

/** A match of the query: the message it is in, and which of that message's matches it is. */
export interface Match {
  id: string
  k: number
}

/** The query as a pattern: in any case, and a space in it matching any run of white space, as
 * a line break in a paragraph. Null for a query of white space alone. */
export function pattern(query: string): RegExp | null {
  const words = query.trim().split(/\s+/).filter(Boolean)
  if (!words.length) return null
  return new RegExp(words.map((w) => w.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')).join('\\s+'), 'giu')
}

/** Where `query` occurs in `text`, as [start, end] offsets, from the first. */
export function occurrences(text: string, query: RegExp | null): [number, number][] {
  if (!query) return []
  const found: [number, number][] = []
  query.lastIndex = 0
  for (const m of text.matchAll(query)) found.push([m.index, m.index + m[0].length])
  return found
}

/** The Markdown a message shows as its text, in the order shown: a question's; a reply's said
 * between its steps (in its work panel, or between the work) and its answer. Neither its
 * reasoning nor its steps, nor a note of a picture being made. */
export function shownTexts(msg: Msg): string[] {
  if (msg.event) return []
  if (msg.role === 'user') return msg.content ? [msg.content] : []
  const { work, answer } = turnParts(msg, false)
  return [...work.map((r) => r.said), answer].filter(Boolean)
}

/** what the page leaves out of a message's text: a code block's language and Copy, a formula's
 * TeX source, the caret of a reply being written */
const NOT_TEXT = '.codehead, annotation, annotation-xml, .caret, button'

/** A piece of a message's text on the page, or off it: its text, and the text nodes it is made
 * of, each with where it starts in the text. */
export interface Runs {
  text: string
  nodes: Text[]
  starts: number[]
}

/** The text of what `root` holds, as the reader sees it. */
export function textRuns(root: Node): Runs {
  const runs: Runs = { text: '', nodes: [], starts: [] }
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT | NodeFilter.SHOW_TEXT, {
    acceptNode: (node) =>
      node instanceof Element && node.matches(NOT_TEXT)
        ? NodeFilter.FILTER_REJECT
        : NodeFilter.FILTER_ACCEPT,
  })
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    if (!(node instanceof Text) || !node.data) continue
    runs.nodes.push(node)
    runs.starts.push(runs.text.length)
    runs.text += node.data
  }
  return runs
}

/** The text from `start` to `end` of `runs` as a range on the page. */
export function rangeOf(runs: Runs, start: number, end: number): Range {
  /** the node an offset is in: where two meet, a start is in the second, an end in the first */
  const at = (offset: number, isEnd: boolean): [Text, number] => {
    let lo = 0
    let hi = runs.nodes.length - 1
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1
      const from = runs.starts[mid]!
      if (from < offset || (from === offset && !isEnd)) lo = mid
      else hi = mid - 1
    }
    return [runs.nodes[lo]!, offset - runs.starts[lo]!]
  }
  const range = document.createRange()
  range.setStart(...at(start, false))
  range.setEnd(...at(end, true))
  return range
}

/** each message's texts off the page, as last rendered, by the Markdown they were rendered from */
const rendered = new WeakMap<Msg, { from: string; texts: string[] }>()

/** The text of each of a message's `shownTexts`, rendered as Markdown.svelte renders them. */
export function plainTexts(msg: Msg): string[] {
  const shown = shownTexts(msg)
  const from = shown.join('\u0000') + '\u0000' + (msg.sources?.length ?? 0)
  const last = rendered.get(msg)
  if (last?.from === from) return last.texts
  const texts = shown.map((text) => {
    const box = document.createElement('template')
    box.innerHTML = segments(text, msg.sources)
      .map((s) => (s.kind === 'code' ? `<pre><code>${esc(s.text)}</code></pre>` : s.html))
      .join('')
    return textRuns(box.content).text
  })
  rendered.set(msg, { from, texts })
  return texts
}

/** The longest word of the query, when it is plain letters and digits: one a message's Markdown
 * must hold to show it, so that a message without it isn't rendered to be searched. A word of
 * other letters may come of the Markdown otherwise (`\mu` in a formula shows μ). */
export function mustHold(query: string): RegExp | null {
  const words = query.match(/[a-z0-9]+/gi) ?? []
  const longest = words.reduce((a, b) => (b.length > a.length ? b : a), '')
  return longest ? new RegExp(longest, 'i') : null
}

/** Every match of `query` in `messages`, from the first message. */
export function findIn(messages: readonly Msg[], query: string): Match[] {
  const re = pattern(query)
  if (!re) return []
  const hold = mustHold(query)
  const found: Match[] = []
  for (const msg of messages) {
    if (hold && !shownTexts(msg).some((t) => hold.test(t))) continue
    let k = 0
    for (const text of plainTexts(msg)) {
      const count = occurrences(text, re).length
      for (let n = 0; n < count; n++) found.push({ id: msg.id, k: k++ })
    }
  }
  return found
}

/** The text pieces of a message on the page, in the order of its `shownTexts`. */
const pieces = (el: Element) => [...el.querySelectorAll('.md')]

/** Each match of `query` in a message on the page, as a range, in order. */
export function rangesIn(el: Element, query: string): Range[] {
  const re = pattern(query)
  return pieces(el).flatMap((piece) => {
    const runs = textRuns(piece)
    return occurrences(runs.text, re).map(([start, end]) => rangeOf(runs, start, end))
  })
}
