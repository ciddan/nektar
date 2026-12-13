// What a run step's code is, as its card names it (RunStep.svelte): Python, a shell script, or
// JavaScript or TypeScript with the runtime that ran it. Node, bun and Deno each take both, and
// the step keeps only which ran it, so TypeScript is told from the code itself.

import type { RunStep } from './convs.svelte'

const RUNTIMES: Partial<Record<RunStep['language'], string>> = {
  node: 'Node',
  bun: 'bun',
  deno: 'Deno',
}

/** Marks of TypeScript that JavaScript never has: a type or an interface declared, an enum, a
 * variable or a parameter given a type, a function's return type, or `as` a type. */
const TYPED = [
  /^\s*(export\s+)?(interface|enum)\s+[A-Za-z_$][\w$]*/m,
  /^\s*(export\s+)?type\s+[A-Za-z_$][\w$]*\s*(<[^>]*>)?\s*=/m,
  /\b(const|let|var)\s+[A-Za-z_$][\w$]*\s*:\s*[A-Za-z_${[(]/,
  /[(,]\s*[A-Za-z_$][\w$]*\??\s*:\s*(string|number|boolean|unknown|any|void|never|[A-Z][\w$]*)\b/,
  /\)\s*:\s*(string|number|boolean|unknown|any|void|never|Promise\b|[A-Z][\w$]*)[\w$<>[\]| ]*\s*(\{|=>)/,
  /\bas\s+(const|string|number|boolean|unknown|any)\b/,
]

/** Whether code reads as TypeScript rather than plain JavaScript. */
export function looksTyped(code: string): boolean {
  return TYPED.some((mark) => mark.test(code))
}

/** How a run's card names its code: the language, the runtime that ran it if it says one, and
 * the language its code block is highlighted as. */
export function runLanguage(step: Pick<RunStep, 'language' | 'code'>): {
  what: string
  runtime?: string
  lang: string
} {
  const runtime = RUNTIMES[step.language]
  if (runtime) {
    const typed = looksTyped(step.code)
    return {
      what: typed ? 'TypeScript' : 'JavaScript',
      runtime,
      lang: typed ? 'typescript' : 'javascript',
    }
  }
  return step.language === 'bash'
    ? { what: 'a shell script', lang: 'bash' }
    : { what: 'Python', lang: 'python' }
}
