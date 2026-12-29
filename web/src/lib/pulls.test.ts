import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import type { LlamaPull } from './server-types'
import { eventServer } from './event-streams.test-server'
import { isPulling, pullFollower, pullPercent } from './pulls'

const pull = (more: Partial<LlamaPull> = {}): LlamaPull => ({
  id: 'p1',
  model: 'tiny',
  repo: 'unsloth/tiny',
  phase: 'downloading',
  file: null,
  bytes_done: 0,
  bytes_total: 100,
  message: null,
  ...more,
})

let server: ReturnType<typeof eventServer>
/** what the server says its last download is, or that it can't be asked */
let current: LlamaPull | null | Error
/** what the page was shown and told, in order */
let told: string[]

const follow = pullFollower<LlamaPull>({
  path: (id) => '/llama/pull?id=' + id,
  async current() {
    if (current instanceof Error) throw current
    return current
  },
  show: ({ id, phase, bytes_done }) => told.push(`${id} ${phase} ${bytes_done}`),
  over: () => told.push('over'),
  gone: () => told.push('gone'),
})

const pass = (ms = 0) => vi.advanceTimersByTimeAsync(ms)

beforeEach(() => {
  vi.useFakeTimers()
  server = eventServer()
  current = null
  told = []
})

afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

test('a download is shown as it goes on, to its end', async () => {
  void follow(pull())
  await pass()
  expect(server.last.path).toBe('/llama/pull?id=p1')
  server.last.send(pull({ bytes_done: 50 }))
  // the connection drops, and the server sends the download as it is then
  await pass()
  server.last.drop()
  await pass(500)
  server.last.send(pull({ bytes_done: 80 }))
  server.last.send(pull({ phase: 'done', bytes_done: 100 }))
  server.last.close()
  await pass(60_000)
  expect(told).toEqual([
    'p1 downloading 0',
    'p1 downloading 50',
    'p1 downloading 80',
    'p1 done 100',
    'over',
  ])
  expect(server.streams).toHaveLength(2)
})

test('one that has ended is shown, and not followed', async () => {
  await follow(pull({ phase: 'failed' }))
  expect(told).toEqual(['p1 failed 0'])
  expect(server.streams).toHaveLength(0)
})

test('one the server has no more is gone, once the server can say so', async () => {
  void follow(pull())
  await pass()
  server.gone = true
  current = new Error('away')
  server.last.drop()
  await pass(5000)
  expect(told).toEqual(['p1 downloading 0'])
  current = null
  await pass(5000)
  expect(told).toEqual(['p1 downloading 0', 'gone'])
})

test('one the server has, and has no stream of, is asked for with a pause between', async () => {
  void follow(pull())
  await pass()
  server.gone = true
  current = pull()
  server.last.drop()
  vi.mocked(fetch).mockClear()
  await pass(5000)
  expect(vi.mocked(fetch).mock.calls.length).toBeLessThanOrEqual(5)
  server.gone = false
  await pass(1000)
  server.last.send(pull({ phase: 'done', bytes_done: 100 }))
  await pass()
  expect(told).toEqual(['p1 downloading 0', 'p1 done 100', 'over'])
})

test('another that took its place is followed instead', async () => {
  void follow(pull())
  await pass()
  server.gone = true
  current = pull({ id: 'p2' })
  server.last.drop()
  await pass(499)
  server.gone = false
  const refused = vi.mocked(fetch)
  refused.mockResolvedValueOnce(new Response('{}', { status: 404 }))
  await pass(1)
  expect(told).toEqual(['p1 downloading 0', 'p2 downloading 0', 'over'])
  expect(server.last.path).toBe('/llama/pull?id=p2')
  server.last.send(pull({ id: 'p2', phase: 'done' }))
  await pass()
  expect(told.slice(3)).toEqual(['p2 done 0', 'over'])
})

test('a download shown in place of another lets go of the first', async () => {
  void follow(pull())
  await pass()
  const first = server.last
  void follow(pull({ id: 'p2' }))
  await pass()
  expect(first.aborted).toBe(true)
  expect(server.streams).toHaveLength(2)
  expect(told).toEqual(['p1 downloading 0', 'p2 downloading 0'])
})

test('how much is here is said once the size is known, and never more than all of it', () => {
  expect(pullPercent(pull({ bytes_done: 33, bytes_total: 0 }))).toBeNull()
  expect(pullPercent(pull({ bytes_done: 339, bytes_total: 1000 }))).toBe(33)
  expect(pullPercent(pull({ bytes_done: 120 }))).toBe(100)
  expect(isPulling(null)).toBe(false)
  expect((['cancelling', 'cancelled'] as const).map((phase) => isPulling({ phase }))).toEqual([
    true,
    false,
  ])
})
