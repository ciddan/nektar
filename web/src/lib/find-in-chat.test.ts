import { describe, expect, test } from 'vitest'
import type { Msg } from './convs.svelte'
import { mustHold, occurrences, pattern, shownTexts } from './find-in-chat'

const found = (text: string, query: string) =>
  occurrences(text, pattern(query)).map(([start, end]) => text.slice(start, end))

describe('occurrences', () => {
  test('finds every one, in any case', () => {
    expect(found('Tally the rows; tally them again. TALLY.', 'tally')).toEqual([
      'Tally',
      'tally',
      'TALLY',
    ])
  })

  test('takes what is typed as text, not as a pattern', () => {
    expect(found('a (b) a.b axb [c]', 'a.b')).toEqual(['a.b'])
    expect(found('a (b) a.b axb [c]', '(b)')).toEqual(['(b)'])
    expect(found('a (b) a.b axb [c]', '[c]')).toEqual(['[c]'])
  })

  test('a space matches any run of white space, as a line break in a paragraph', () => {
    expect(found('the counts\nare taken at  noon', 'counts are taken at noon')).toEqual([
      'counts\nare taken at  noon',
    ])
  })

  test('white space at the ends is left out', () => {
    expect(found('one two', '  two ')).toEqual(['two'])
  })

  test('nothing for a query of white space alone, or none', () => {
    expect(pattern('   ')).toBeNull()
    expect(occurrences('anything', null)).toEqual([])
  })

  test('the offsets are the text’s, with letters that change length in lower case', () => {
    const text = 'İstanbul and istanbul'
    expect(occurrences(text, pattern('and'))).toEqual([[9, 12]])
  })

  test('the same pattern searches several texts, each from its start', () => {
    const re = pattern('ab')
    expect(occurrences('ab ab', re)).toHaveLength(2)
    expect(occurrences('ab', re)).toHaveLength(1)
  })
})

describe('mustHold', () => {
  test('the longest word of plain letters and digits', () => {
    expect(mustHold('the counts are')?.source).toBe('counts')
    expect(mustHold('σ = 3')?.source).toBe('3')
  })

  test('none when the query has no such word', () => {
    expect(mustHold('μ σ')).toBeNull()
    expect(mustHold('')).toBeNull()
  })
})

const msg = (fields: Partial<Msg>): Msg => ({
  id: 'm1',
  parent: null,
  created: 0,
  role: 'assistant',
  content: '',
  ...fields,
})

describe('shownTexts', () => {
  test("a question's text", () => {
    expect(shownTexts(msg({ role: 'user', content: 'What changed?' }))).toEqual(['What changed?'])
    expect(shownTexts(msg({ role: 'user', content: '' }))).toEqual([])
  })

  test("a reply's answer, without its reasoning", () => {
    expect(shownTexts(msg({ content: 'The answer.', reasoning: 'Thinking it over.' }))).toEqual([
      'The answer.',
    ])
  })

  test("a reply's text between its steps, then its answer, in the order written", () => {
    const reply = msg({
      content: 'First I run it. It printed 3.',
      steps: [{ kind: 'run', language: 'python', code: 'print(3)', state: 'ok' }],
      rounds: [{ reasoning: 0, content: 'First I run it.'.length, steps: 1 }],
    })
    expect(shownTexts(reply)).toEqual(['First I run it.', 'It printed 3.'])
  })

  test('nothing of a note about a picture being made', () => {
    expect(shownTexts(msg({ content: 'A picture', event: 'picture' }))).toEqual([])
  })
})
