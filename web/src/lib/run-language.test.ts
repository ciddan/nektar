import { describe, expect, it } from 'vitest'
import { looksTyped, runLanguage } from './run-language'

describe('looksTyped', () => {
  it('finds the marks of TypeScript', () => {
    for (const code of [
      'interface Point { x: number }',
      'export type Id = string',
      'type Pair<T> = [T, T]',
      'enum Colour { Red }',
      'const n: number = 1',
      'let names: string[] = []',
      'function add(a: number, b: number) { return a + b }',
      'const f = (path?: string) => path',
      'function now(): Date { return new Date() }',
      'async function load(): Promise<string> { return "" }',
      'const all = [1, 2] as const',
    ]) {
      expect(looksTyped(code), code).toBe(true)
    }
  })

  it('leaves plain JavaScript alone', () => {
    for (const code of [
      'console.log(1)',
      'const point = { x: 1, y: 2 }',
      'const label = ok ? "yes" : "no"',
      'switch (n) { case 1: break; default: break }',
      'fn({ type: "a" })',
      'const typeName = typeof x',
      "import fs from 'node:fs'\nconsole.log(fs.readdirSync('/work/in'))",
      'const re = /a:b/',
    ]) {
      expect(looksTyped(code), code).toBe(false)
    }
  })
})

describe('runLanguage', () => {
  it('names the runtime, and the language from the code', () => {
    expect(runLanguage({ language: 'node', code: 'console.log(1)' })).toEqual({
      what: 'JavaScript',
      runtime: 'Node',
      lang: 'javascript',
    })
    expect(runLanguage({ language: 'deno', code: 'const n: number = 1' })).toEqual({
      what: 'TypeScript',
      runtime: 'Deno',
      lang: 'typescript',
    })
    expect(runLanguage({ language: 'bun', code: '' }).runtime).toBe('bun')
    expect(runLanguage({ language: 'python', code: 'print(1)' })).toEqual({
      what: 'Python',
      lang: 'python',
    })
    expect(runLanguage({ language: 'bash', code: 'ls' }).what).toBe('a shell script')
  })
})
