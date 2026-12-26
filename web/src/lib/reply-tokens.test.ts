import { expect, test } from 'vitest'
import { tokensAtEnd } from './reply-tokens'

const rounds = [{ reasoning: 0, content: 0, steps: 1 }]

test('what earlier rounds wrote is in the last prompt, and is not counted again', () => {
  const stats = { prompt: 160_000, out: 7000, last: 400 }
  expect(tokensAtEnd({ stats, rounds })).toEqual({ tokens: 160_400, approx: false })
})

test('a reply of one round is its prompt and what it wrote', () => {
  expect(tokensAtEnd({ stats: { prompt: 500, out: 40 } })).toEqual({ tokens: 540, approx: false })
})

test('a reply with rounds saved before the last was counted alone shows its prompt, as a guess', () => {
  const stats = { prompt: 160_000, out: 7000 }
  expect(tokensAtEnd({ stats, rounds })).toEqual({ tokens: 160_000, approx: true })
})

test('a reply that stopped before its count came shows what it wrote', () => {
  expect(tokensAtEnd({ stats: { out: 12, approx: true } })).toEqual({ tokens: 12, approx: true })
  expect(tokensAtEnd({})).toBeNull()
})
