import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import {
  clock,
  leftWriting,
  loadBegan,
  readBegan,
  startClock,
  tokenCame,
  writingSeconds,
} from './turn-clock.svelte'

/** The time the clock reads, in ms. */
let now = 0

beforeEach(() => {
  now = 1000
  vi.spyOn(performance, 'now').mockImplementation(() => now)
  startClock()
})

afterEach(() => vi.restoreAllMocks())

test('a turn starts with nothing left of the one before', () => {
  now = 2000
  loadBegan()
  now = 3000
  tokenCame()
  leftWriting()
  now = 5000
  startClock()
  expect(clock).toEqual({
    started: 5000,
    loading: 5000,
    reading: 5000,
    firstToken: 0,
    tokens: 0,
    away: 0,
    awaySince: 0,
  })
})

test('the load and the reading are timed from when each began', () => {
  now = 1500
  loadBegan()
  now = 4000
  readBegan()
  expect(clock).toMatchObject({ started: 1000, loading: 1500, reading: 4000 })
})

test('the writing is timed from the first token', () => {
  expect(writingSeconds(now)).toBe(0)
  now = 2000
  tokenCame()
  now = 3000
  tokenCame()
  expect(clock.tokens).toBe(2)
  expect(writingSeconds(3500)).toBe(1.5)
})

test('time away from writing is not counted, while it lasts or after', () => {
  now = 2000
  tokenCame()
  now = 3000
  leftWriting()
  // a second phase that isn't writing doesn't start the stretch again
  now = 4000
  leftWriting()
  expect(writingSeconds(6000)).toBe(1)
  now = 7000
  tokenCame()
  expect(clock).toMatchObject({ away: 4000, awaySince: 0, tokens: 2 })
  expect(writingSeconds(8000)).toBe(2)
})

test('a phase before the first token is no time away', () => {
  leftWriting()
  expect(clock.awaySince).toBe(0)
})
