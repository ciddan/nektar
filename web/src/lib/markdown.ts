// Markdown to HTML, safe because everything is escaped first. Carried over from colibri's
// page (ui/index.html, Apache-2.0): headings, lists, tables, inline code, bold, italics, links,
// fenced code blocks and LaTeX math (math.js). No library.
import { mathCut, mathPut } from './math'
import { esc, webUrl } from './util'

export interface Source {
  url: string
  title?: string
}

const inline = (s: string): string =>
  s
    .replace(/`([^`]+)`/g, (_m, c: string) => `<code class="inl">${c}</code>`)
    .replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>')
    .replace(/(^|[^*])\*([^*\s][^*]*)\*/g, '$1<em>$2</em>')
    .replace(
      // \u0002 and \u0003 are math.js's formula marks, never part of a link
      // oxlint-disable-next-line no-control-regex
      /\[([^\]]+)\]\((https?:\/\/[^)\s\u0002\u0003]+)\)/g,
      '<a href="$2" target="_blank" rel="noopener">$1</a>',
    )

/** [1] or [1, 3] in an answer: links to those sources, when the turn has sources. */
function citeify(html: string, sources?: Source[] | null): string {
  if (!sources?.length) return html
  return html.replace(/\[(\d{1,2}(?:\s*,\s*\d{1,2})*)\]/g, (m, list: string) => {
    const ns = list.split(/\s*,\s*/).map(Number)
    if (!ns.every((n) => n >= 1 && n <= sources.length)) return m
    return ns
      .map((n) => {
        const s = sources[n - 1]!
        return `<a class="cite" href="${esc(webUrl(s.url))}" target="_blank" rel="noopener" title="${esc(s.title || s.url)}">${n}</a>`
      })
      .join('')
  })
}

/** Markdown without fenced code blocks. */
export function mdBlock(text: string, sources?: Source[] | null): string {
  const math = mathCut(text)
  // formulas are cut out first, so escaping and the markdown rules leave them alone
  const lines = esc(math.s).split('\n')
  let out = ''
  let list: 'ul' | 'ol' | null = null
  let paragraph: string[] = []
  let table: string[] = []
  const closeParagraph = () => {
    if (paragraph.length) {
      out += `<p>${inline(paragraph.join('<br>'))}</p>`
      paragraph = []
    }
  }
  const closeList = () => {
    if (list) {
      out += `</${list}>`
      list = null
    }
  }
  const closeTable = () => {
    if (!table.length) return
    const rows = table
      .filter((r) => !/^\s*\|?\s*:?-{2,}/.test(r))
      .map((r) =>
        r
          .replace(/^\s*\||\|\s*$/g, '')
          .split('|')
          .map((c) => inline(c.trim())),
      )
    const head = rows[0] ?? []
    out +=
      `<div class="tablewrap"><table class="table mdtable"><thead><tr>${head.map((c) => `<th>${c}</th>`).join('')}</tr></thead>` +
      `<tbody>${rows
        .slice(1)
        .map((r) => `<tr>${r.map((c) => `<td>${c}</td>`).join('')}</tr>`)
        .join('')}</tbody></table></div>`
    table = []
  }
  for (const line of lines) {
    let m: RegExpMatchArray | null
    if (/^\s*\|.*\|\s*$/.test(line)) {
      closeParagraph()
      closeList()
      table.push(line)
      continue
    }
    closeTable()
    if ((m = line.match(/^(#{1,4})\s+(.*)/))) {
      closeParagraph()
      closeList()
      const h = m[1]!.length + 2
      out += `<h${h} class="mdh">${inline(m[2]!)}</h${h}>`
      continue
    }
    if ((m = line.match(/^\s*[-*]\s+(.*)/))) {
      closeParagraph()
      if (list !== 'ul') {
        closeList()
        out += '<ul>'
        list = 'ul'
      }
      out += `<li>${inline(m[1]!)}</li>`
      continue
    }
    if ((m = line.match(/^\s*(\d{1,9})[.)]\s+(.*)/))) {
      closeParagraph()
      if (list !== 'ol') {
        closeList()
        // a list that goes on after a code block or a paragraph goes on counting
        const start = Number(m[1])
        out += start === 1 ? '<ol>' : `<ol start="${start}">`
        list = 'ol'
      }
      out += `<li>${inline(m[2]!)}</li>`
      continue
    }
    // A blank line ends a paragraph. A list goes on past it when its next item follows, as
    // models often leave a blank line between items; anything else after it ends the list.
    if (!line.trim()) {
      closeParagraph()
      continue
    }
    closeList()
    paragraph.push(line)
  }
  closeParagraph()
  closeList()
  closeTable()
  return mathPut(citeify(out, sources), math.list)
}

export interface Segment {
  kind: 'prose' | 'code'
  text: string
  /** a code block's language, lower case; '' when the fence names none */
  lang: string
  /** a code block whose closing fence has arrived */
  closed: boolean
}

/** Splits an answer at its fenced code blocks. A block still being written (no closing fence
 * yet) runs to the end of the text. */
export function splitFences(text: string): Segment[] {
  const segments: Segment[] = []
  const fence = /```([\w+-]*)[^\n]*\n([\s\S]*?)(```|$)/g
  let rest = 0
  for (const m of text.matchAll(fence)) {
    if (m.index > rest)
      segments.push({ kind: 'prose', text: text.slice(rest, m.index), lang: '', closed: true })
    const closed = !!m[3]
    segments.push({ kind: 'code', text: m[2] ?? '', lang: (m[1] ?? '').toLowerCase(), closed })
    rest = m.index + m[0].length
    if (!closed) return segments
  }
  if (rest < text.length)
    segments.push({ kind: 'prose', text: text.slice(rest), lang: '', closed: true })
  return segments
}

/** A finished code block that holds a whole HTML page, which the preview panel can show. */
export const isHtmlPage = (seg: Segment) =>
  seg.kind === 'code' &&
  seg.closed &&
  (seg.lang === 'html' || /^\s*<!doctype html|^\s*<html/i.test(seg.text))
