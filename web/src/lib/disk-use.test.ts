import { describe, expect, it } from 'vitest'
import { diskParts, measuredAgo } from './disk-use'

describe('disk use', () => {
  it('gives each kind its share of the whole, in the bar order', () => {
    const parts = diskParts({
      models: 600,
      files: 200,
      repos: 100,
      code: 50,
      trainings: 0,
      database: 50,
      other: 0,
    })
    expect(parts.map((p) => p.key)).toEqual([
      'models',
      'files',
      'repos',
      'code',
      'trainings',
      'database',
      'other',
    ])
    expect(parts.map((p) => p.share)).toEqual([0.6, 0.2, 0.1, 0.05, 0, 0.05, 0])
    expect(parts.find((p) => p.key === 'files')?.bytes).toBe(200)
  })

  it('has no shares of nothing', () => {
    const none = { models: 0, files: 0, repos: 0, code: 0, trainings: 0, database: 0, other: 0 }
    const parts = diskParts(none)
    expect(parts.every((p) => p.share === 0)).toBe(true)
  })

  it('says how long ago the folders were measured', () => {
    const now = 10 * 60 * 60 * 1000
    expect(measuredAgo(now - 5000, now)).toBe('just now')
    expect(measuredAgo(now + 5000, now)).toBe('just now')
    expect(measuredAgo(now - 60_000, now)).toBe('1 minute ago')
    expect(measuredAgo(now - 3 * 60_000 - 10, now)).toBe('3 minutes ago')
    expect(measuredAgo(now - 60 * 60_000, now)).toBe('1 hour ago')
    expect(measuredAgo(now - 5 * 60 * 60_000, now)).toBe('5 hours ago')
  })
})
