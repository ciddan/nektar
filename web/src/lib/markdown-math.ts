// Formulas in Markdown, as models write them: `$…$` or `\(…\)` in a line, and `$$…$$`, `\[…\]` or
// a bare `\begin{align}…\end{align}` (and equation, gather, multline) as display math, in a line
// or on lines of their own. math.js turns each into MathML; one it can't read stays as written.
//
// An inline `$` follows Pandoc: a non-space right after the opening `$`, a non-space right before
// the closing one, and no digit right after it, so "$5 and $10" stays text. `\$` is a dollar.
import type { MarkdownIt, StateBlock, StateInline, Token } from 'markdown-it'
import { texToMathML } from './math'
import { esc } from './util'

interface Formula {
  tex: string
  display: boolean
  /** where the formula's source ends, after its closing mark */
  end: number
}

/** `\(…\)` or `\[…\]`, from `start` (the backslash) up to `max`. */
function between(src: string, start: number, max: number, close: string, display: boolean) {
  const end = src.indexOf(close, start + 2)
  if (end < 0 || end + close.length > max) return null
  const tex = src.slice(start + 2, end)
  return tex.trim() ? { tex, display, end: end + close.length } : null
}

/** `$…$` with Pandoc's rule, from `start` (the dollar) up to `max`. */
function dollar(src: string, start: number, max: number): Formula | null {
  const first = src[start + 1]
  if (first === undefined || /\s/.test(first)) return null
  let close = src.indexOf('$', start + 1)
  while (close > 0 && src[close - 1] === '\\') close = src.indexOf('$', close + 1)
  if (close < 0 || close >= max) return null
  const tex = src.slice(start + 1, close)
  const after = src[close + 1] ?? ''
  if (/\s$/.test(tex) || /\d/.test(after) || tex.includes('`')) return null
  return { tex, display: false, end: close + 1 }
}

function findInline(src: string, start: number, max: number): Formula | null {
  if (src.startsWith('$$', start)) {
    const close = src.indexOf('$$', start + 2)
    if (close < 0 || close + 2 > max) return null
    const tex = src.slice(start + 2, close)
    return tex.trim() ? { tex, display: true, end: close + 2 } : null
  }
  if (src[start] === '$') return dollar(src, start, max)
  if (src.startsWith('\\(', start)) return between(src, start, max, '\\)', false)
  if (src.startsWith('\\[', start)) return between(src, start, max, '\\]', true)
  return null
}

function inlineMath(state: StateInline, silent: boolean): boolean {
  const formula = findInline(state.src, state.pos, state.posMax)
  if (!formula) return false
  if (!silent) {
    const token = state.push('math', 'math', 0)
    token.content = formula.tex
    token.markup = state.src.slice(state.pos, formula.end)
    token.meta = { display: formula.display }
  }
  state.pos = formula.end
  return true
}

const ENVIRONMENT = /^\\begin\{(equation|align|gather|multline|eqnarray|alignat)(\*?)\}/

/** How a display formula that starts a line opens and closes. */
function opening(line: string): { open: string; close: string; keepMarks: boolean } | null {
  if (line.startsWith('$$')) return { open: '$$', close: '$$', keepMarks: false }
  if (line.startsWith('\\[')) return { open: '\\[', close: '\\]', keepMarks: false }
  const environment = ENVIRONMENT.exec(line)
  if (environment)
    return {
      open: environment[0],
      close: `\\end{${environment[1]}${environment[2]}}`,
      // the environment is part of the formula
      keepMarks: true,
    }
  return null
}

/** A display formula on lines of its own: the closing mark ends a line. */
function blockMath(state: StateBlock, startLine: number, endLine: number, silent: boolean) {
  if (state.sCount[startLine]! - state.blkIndent >= 4) return false
  const lineStart = (line: number) => state.bMarks[line]! + state.tShift[line]!
  const start = lineStart(startLine)
  const marks = opening(state.src.slice(start, state.eMarks[startLine]))
  if (!marks) return false

  for (let line = startLine; line < endLine; line++) {
    const from = line === startLine ? start + marks.open.length : lineStart(line)
    const text = state.src.slice(from, state.eMarks[line])
    const at = text.indexOf(marks.close)
    if (at < 0) continue
    // text after the closing mark: a formula inside a paragraph, for the inline rule
    if (text.slice(at + marks.close.length).trim()) return false
    if (silent) return true

    const end = from + at + marks.close.length
    const token = state.push('math', 'math', 0)
    token.block = true
    token.content = marks.keepMarks
      ? state.src.slice(start, end)
      : state.src.slice(start + marks.open.length, from + at)
    token.markup = state.src.slice(start, end)
    token.meta = { display: true }
    token.map = [startLine, line + 1]
    state.line = line + 1
    return true
  }
  // not closed (yet, while a reply is being written): text until it is
  return false
}

function renderMath(tokens: Token[], index: number): string {
  const token = tokens[index]!
  const display = token.meta?.display === true
  const mathml = texToMathML(token.content, display)
  if (mathml !== null) return token.block ? mathml + '\n' : mathml
  const text = esc(token.markup)
  return token.block ? `<p>${text}</p>\n` : text
}

export function mathPlugin(md: MarkdownIt): void {
  // before `escape`, which would take the backslash of `\(` and `\[`
  md.inline.ruler.before('escape', 'math', inlineMath)
  md.block.ruler.before('fence', 'math', blockMath, {
    alt: ['paragraph', 'reference', 'blockquote', 'list'],
  })
  md.renderer.rules.math = renderMath
}
