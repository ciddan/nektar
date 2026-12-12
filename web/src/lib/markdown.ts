// Markdown to HTML with markdown-it: CommonMark, plus tables, strikethrough, web addresses as
// links and LaTeX math (markdown-math.ts). Raw HTML in the text is escaped, never kept, so a
// message can't add elements to the page.
//
// Differences from plain CommonMark, for chat:
// - a single line break stays a line break, as people and models mean it;
// - no pictures: ![x](https://…) is a link to the picture, as fetching it would tell a
//   stranger's server that the message was read;
// - no indented code: pasted text with leading spaces stays text (models fence their code);
// - links open outside the app, and only http, https and mailto addresses are links;
// - headings start at h3, below the page's own.
import MarkdownIt, { type Env, type StateCore, type Token } from 'markdown-it'
import { highlightCode } from './highlighting.svelte'
import { mathPlugin } from './markdown-math'
import { esc, webUrl } from './util'

export interface Source {
  url: string
  title?: string
}

interface ChatEnv extends Env {
  /** a reply's web search results, for its [1] citations */
  sources?: Source[] | null
}

const md = new MarkdownIt({ html: false, breaks: true, linkify: true, typographer: false })
md.disable(['image', 'code'])
// only addresses written with their scheme: "main.rs" is a file, not a site in Serbia
md.linkify.set({ fuzzyLink: false, fuzzyEmail: false })
md.validateLink = (url) => /^(https?:|mailto:)/i.test(url.trim())
md.use(mathPlugin)

// headings two levels down, below the page's own h1 and h2
md.core.ruler.push('chat_headings', (state: StateCore) => {
  for (const token of state.tokens) {
    if (token.type !== 'heading_open' && token.type !== 'heading_close') continue
    token.tag = `h${Math.min(6, Number(token.tag.slice(1)) + 2)}`
    if (token.nesting === 1) token.attrJoin('class', 'mdh')
  }
})

// [1] or [1, 3] in a reply's own text (not in code or a link): its sources, when it has them
const CITATION = /\[(\d{1,2}(?:\s*,\s*\d{1,2})*)\]/g
md.core.ruler.push('citations', (state: StateCore) => {
  const sources = (state.env as ChatEnv).sources
  if (!sources?.length) return
  for (const block of state.tokens) {
    if (block.type !== 'inline' || !block.children) continue
    const children: Token[] = []
    let inLink = 0
    for (const token of block.children) {
      if (token.type === 'link_open') inLink++
      if (token.type === 'link_close') inLink--
      if (token.type === 'text' && !inLink) children.push(...cite(state, token, sources))
      else children.push(token)
    }
    block.children = children
  }
})

/** A text token split at its citations, each a `cite` token. */
function cite(state: StateCore, token: Token, sources: Source[]): Token[] {
  const parts: Token[] = []
  let rest = 0
  for (const match of token.content.matchAll(CITATION)) {
    const numbers = match[1]!.split(/\s*,\s*/).map(Number)
    if (!numbers.every((n) => n >= 1 && n <= sources.length)) continue
    if (match.index > rest) parts.push(textToken(state, token.content.slice(rest, match.index)))
    for (const n of numbers) {
      const citation = new state.Token('cite', 'a', 0)
      citation.meta = { n, source: sources[n - 1] }
      parts.push(citation)
    }
    rest = match.index + match[0].length
  }
  if (!parts.length) return [token]
  if (rest < token.content.length) parts.push(textToken(state, token.content.slice(rest)))
  return parts
}

function textToken(state: StateCore, content: string): Token {
  const token = new state.Token('text', '', 0)
  token.content = content
  return token
}

const rules = md.renderer.rules

rules.cite = (tokens, index) => {
  const { n, source } = tokens[index]!.meta as { n: number; source: Source }
  return `<a class="cite" href="${esc(webUrl(source.url))}" target="_blank" rel="noopener" title="${esc(source.title || source.url)}">${n}</a>`
}

rules.code_inline = (tokens, index) => `<code class="inl">${esc(tokens[index]!.content)}</code>`

// a table scrolls sideways in its own frame
rules.table_open = () => '<div class="tablewrap"><table class="table mdtable">\n'
rules.table_close = () => '</table></div>\n'

rules.link_open = (tokens, index, options, _env, self) => {
  const token = tokens[index]!
  token.attrSet('target', '_blank')
  token.attrSet('rel', 'noopener')
  return self.renderToken(tokens, index, options)
}

// A code block that isn't a CodeBlock (one in a list or a quote, and all of them in reasoning):
// the same look, without Copy.
rules.fence = (tokens, index) => {
  const token = tokens[index]!
  const lang = fenceLanguage(token.info)
  const code = highlightCode(token.content, lang) ?? esc(token.content)
  return (
    `<div class="codeblock"><div class="codehead"><span>${esc(lang || 'code')}</span></div>` +
    `<pre><code>${code}</code></pre></div>\n`
  )
}

/** A fence's language: the first word of its info string, lower case. */
const fenceLanguage = (info: string) => info.trim().split(/\s+/)[0]?.toLowerCase() ?? ''

/** Markdown as HTML, code blocks included as static blocks. */
export function renderMarkdown(text: string): string {
  return md.render(text)
}

export type Segment =
  | { kind: 'prose'; html: string }
  | {
      kind: 'code'
      text: string
      /** a code block's language, lower case; '' when the fence names none */
      lang: string
      /** a code block whose closing fence has arrived */
      closed: boolean
    }

/** A text cut at its top-level code blocks, which Markdown.svelte shows as CodeBlocks; the
 * Markdown between them as HTML. A block still being written (no closing fence yet) runs to the
 * end of the text. */
export function segments(text: string, sources: Source[] | null = null): Segment[] {
  const env: ChatEnv = { sources }
  const tokens = md.parse(text, env)
  const lines = text.replace(/\r\n?/g, '\n').split('\n')
  const out: Segment[] = []
  let prose: Token[] = []
  const flush = () => {
    if (!prose.length) return
    out.push({ kind: 'prose', html: md.renderer.render(prose, md.options, env) })
    prose = []
  }
  for (const token of tokens) {
    if (token.type === 'fence' && token.level === 0) {
      flush()
      out.push(codeSegment(token, lines))
    } else prose.push(token)
  }
  flush()
  return out
}

/** The text's top-level code blocks alone, without rendering the rest. */
export function codeBlocks(text: string): Extract<Segment, { kind: 'code' }>[] {
  const lines = text.replace(/\r\n?/g, '\n').split('\n')
  return md
    .parse(text, {})
    .filter((token) => token.type === 'fence' && token.level === 0)
    .map((token) => codeSegment(token, lines))
}

function codeSegment(token: Token, lines: string[]): Extract<Segment, { kind: 'code' }> {
  return {
    kind: 'code',
    text: token.content,
    lang: fenceLanguage(token.info),
    closed: isClosed(token, lines),
  }
}

/** markdown-it runs an unclosed fence to the end of the text without saying so: a fence is
 * closed when its last line is a closing fence of the same kind, at least as long. */
function isClosed(token: Token, lines: string[]): boolean {
  const [first, end] = token.map ?? [0, 0]
  if (end - 1 <= first) return false
  const last = (lines[end - 1] ?? '').trim()
  const mark = token.markup[0]!
  return last.length >= token.markup.length && [...last].every((ch) => ch === mark)
}

/** A finished code block that holds a whole HTML page, which the preview panel can show. */
export const isHtmlPage = (seg: Segment) =>
  seg.kind === 'code' &&
  seg.closed &&
  (seg.lang === 'html' || /^\s*<!doctype html|^\s*<html/i.test(seg.text))
