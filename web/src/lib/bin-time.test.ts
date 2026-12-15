import { describe, expect, it } from 'vitest'
import { goesAt, goesIn } from './bin-time'

const HOUR = 60 * 60 * 1000
const DAY = 24 * HOUR

describe('goesIn', () => {
  const binned = 1_000_000

  it('counts days, rounded up, while more than two are left', () => {
    expect(goesIn(binned, 3, binned)).toBe('in 3 days')
    expect(goesIn(binned, 3, binned + 1000)).toBe('in 3 days')
    expect(goesIn(binned, 3, binned + DAY - 1)).toBe('in 3 days')
    expect(goesIn(binned, 3, binned + DAY / 2)).toBe('in 3 days')
  })

  it('counts hours, rounded up, on the last two days', () => {
    expect(goesIn(binned, 3, binned + DAY)).toBe('in 48 hours')
    expect(goesIn(binned, 1, binned)).toBe('in 24 hours')
    expect(goesIn(binned, 1, binned + 20 * HOUR + 1)).toBe('in 4 hours')
  })

  it('says within the hour at the end, and once the time has passed', () => {
    expect(goesIn(binned, 1, binned + DAY - HOUR)).toBe('within the hour')
    expect(goesIn(binned, 1, binned + 2 * DAY)).toBe('within the hour')
  })

  it('goes the days set after it was binned', () => {
    expect(goesAt(binned, 2)).toBe(binned + 2 * DAY)
  })
})
