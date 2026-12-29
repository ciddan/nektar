import { afterEach, expect, test, vi } from 'vitest'
import { dayOf, timeOfDay } from './dates'

afterEach(() => void vi.unstubAllEnvs())

test('a day is told by the calendar, the one the clocks went back on too', () => {
  vi.stubEnv('TZ', 'Europe/Stockholm')
  // on 25 October 2026 they go back, so that day has 25 hours
  const now = new Date(2026, 9, 26, 12)
  const on = (day: number, hour: number, minute = 0) =>
    dayOf(new Date(2026, 9, day, hour, minute).getTime(), now)
  expect([on(26, 0), on(25, 23, 59), on(25, 0, 30), on(24, 23, 59)]).toEqual([
    'Today',
    'Yesterday',
    'Yesterday',
    'Earlier',
  ])
})

test('the time of day has two digits for its minutes', () => {
  expect(timeOfDay(new Date(2026, 0, 5, 14, 5).getTime())).toMatch(/05/)
})
