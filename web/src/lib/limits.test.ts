import { expect, test } from 'vitest'
import { limitsFrom, within } from './limits'
import { LIMITS } from './server-types'

test('a limit is a whole number within its bounds, and else its default', () => {
  const bounds = { default: 10, least: 5, most: 60 }
  expect(within(20, bounds)).toBe(20)
  expect(within(1, bounds)).toBe(5)
  expect(within(1000, bounds)).toBe(60)
  for (const odd of [undefined, null, '20', 7.5, NaN, Infinity])
    expect(within(odd, bounds)).toBe(10)
})

test('with nothing stored, every limit is its default', () => {
  const limits = limitsFrom({})
  expect(Object.keys(limits)).toEqual(Object.keys(LIMITS))
  for (const [key, bounds] of Object.entries(LIMITS))
    expect(limits[key as keyof typeof LIMITS]).toBe(bounds.default)
})

test('each stored limit is kept within its own bounds, and nothing else comes along', () => {
  const stored = { codeRuns: 7, codeSwap: 0, codeTime: 1, binDays: 1000, cloneMb: 'all', theme: 1 }
  expect(limitsFrom(stored)).toEqual({
    ...limitsFrom({}),
    codeRuns: 7,
    codeSwap: 0,
    codeTime: LIMITS.codeTime.least,
    binDays: LIMITS.binDays.most,
  })
})
