// highlight.ts is about 43 KB gzipped, so it loads with the first code block that names a
// language rather than with the page. Until it arrives that code is plain text; then everything
// that drew code while reading `highlighter` draws it again, highlighted.
import type { highlight } from './highlight'

let highlighter: typeof highlight | null = $state(null)
let loading: Promise<void> | null = null

/** Whether highlight.ts has arrived: reading it makes an effect run again when it does. */
export const highlighterLoaded = () => highlighter !== null

/** The code as highlighted HTML, or null: for no language, one highlight.ts doesn't know, or
 * while highlight.ts is still loading. */
export function highlightCode(code: string, lang: string): string | null {
  if (!lang) return null
  if (!highlighter) {
    loading ??= import('./highlight').then((module) => {
      highlighter = module.highlight
    })
    return null
  }
  return highlighter(code, lang)
}
