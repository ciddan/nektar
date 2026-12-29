import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { eventServer } from './event-streams.test-server'
import { followStream } from './follow-stream'

let server: ReturnType<typeof eventServer>

beforeEach(() => {
  vi.useFakeTimers()
  server = eventServer()
})

afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

/** Time goes by, and what waited for it is done. */
const pass = (ms = 0) => vi.advanceTimersByTimeAsync(ms)

/** Follows a stream of words to "end"; what came of it is in `how` once it is over. */
async function following(signal?: AbortSignal) {
  const followed = { words: [] as string[], how: '' }
  void followStream<string>(
    '/turns/t/events',
    (word) => {
      followed.words.push(word)
      return word === 'end'
    },
    signal,
  ).then((how) => (followed.how = how))
  await pass()
  return followed
}

test('events come in order, to the last one and what the server sends after it', async () => {
  const followed = await following()
  server.last.send('a', 1)
  server.last.send('end', 2)
  await pass()
  expect(followed).toEqual({ words: ['a', 'end'], how: '' })
  server.last.send('title', 3)
  server.last.close()
  await pass()
  expect(followed).toEqual({ words: ['a', 'end', 'title'], how: 'ended' })
  expect(server.streams).toHaveLength(1)
})

test('a stream that drops is read again after the last event that had a number', async () => {
  const followed = await following()
  expect(server.last.after).toBeNull()
  server.last.send('a', 1)
  server.last.send('b', 2)
  server.last.send('preview')
  await pass()
  server.last.drop()
  await pass(500)
  expect(server.streams).toHaveLength(2)
  expect(server.last.after).toBe('2')
  // closed before the last event is as good as dropped
  server.last.close()
  await pass(1000)
  server.last.send('end', 3)
  server.last.close()
  await pass()
  expect(followed).toEqual({ words: ['a', 'b', 'preview', 'end'], how: 'ended' })
})

test('one that drops after the last event isn’t read again', async () => {
  const followed = await following()
  server.last.send('end', 1)
  await pass()
  server.last.drop()
  await pass(60_000)
  expect(followed.how).toBe('ended')
  expect(server.streams).toHaveLength(1)
})

test('the waits grow while nothing comes, to five seconds, and are short again after an event', async () => {
  await following()
  const waits: number[] = []
  /** Drops the stream, and notes how long the page waits before it reads it again. */
  const wait = async () => {
    const read = server.streams.length
    server.last.drop()
    let waited = 0
    while (server.streams.length === read) {
      await pass(100)
      waited += 100
    }
    waits.push(waited)
  }
  for (let k = 0; k < 6; k++) await wait()
  expect(waits).toEqual([500, 1000, 2000, 4000, 5000, 5000])
  server.last.send('a', 1)
  await pass()
  await wait()
  expect(waits.at(-1)).toBe(500)
})

test('a page shown again doesn’t sit out the wait', async () => {
  await following()
  server.away = true
  server.last.drop()
  await pass(10_000)
  server.away = false
  server.show(false)
  await pass()
  expect(server.streams).toHaveLength(1)
  server.show(true)
  await pass()
  expect(server.streams).toHaveLength(2)
})

test('a connection gone silent is let go, and one that says it is there is not', async () => {
  const followed = await following()
  const first = server.last
  first.send('a', 1)
  for (let k = 0; k < 8; k++) {
    await pass(15_000)
    first.comment()
  }
  await pass()
  expect(first.aborted).toBe(false)
  await pass(35_000)
  expect(first.aborted).toBe(true)
  expect(server.streams).toHaveLength(2)
  expect(server.last.after).toBe('1')
  server.last.send('end', 2)
  server.last.close()
  await pass()
  expect(followed.how).toBe('ended')
})

test('a stream that says it is there and brings nothing is asked for again', async () => {
  const followed = await following()
  /** The stream says it's there, until the page asks for it again. */
  const saysOnlyThere = async () => {
    const { last } = server
    while (!last.aborted) {
      last.comment()
      await pass(1000)
    }
  }
  // as slow to begin as it likes, it is there each time
  for (let k = 0; k < 5; k++) await saysOnlyThere()
  expect(server.streams).toHaveLength(6)
  expect(followed.how).toBe('')
  // until the server has it no longer
  server.gone = true
  await saysOnlyThere()
  expect(followed).toEqual({ words: [], how: 'gone' })
})

test('one that ends at once each time is not asked for without a pause', async () => {
  await following()
  for (let k = 0; k < 4; k++) {
    server.last.close()
    await pass(100)
  }
  expect(server.streams).toHaveLength(1)
})

test('a page shown again doesn’t trust a connection that has been quiet meanwhile', async () => {
  await following()
  const first = server.last
  first.send('a', 1)
  await pass(1000)
  server.show(true)
  expect(first.aborted).toBe(false)
  await pass(6000)
  server.show(true)
  expect(first.aborted).toBe(true)
  await pass(500)
  expect(server.last.after).toBe('1')
})

test('a stream the server no longer has is gone', async () => {
  const followed = await following()
  server.last.send('a', 1)
  await pass()
  server.gone = true
  server.last.drop()
  await pass(500)
  expect(followed).toEqual({ words: ['a'], how: 'gone' })
})

test('the signal stops it, while it reads and while it waits', async () => {
  const reading = new AbortController()
  const followed = await following(reading.signal)
  reading.abort()
  await pass()
  expect(followed.how).toBe('stopped')
  expect(server.last.aborted).toBe(true)

  const waiting = new AbortController()
  const other = await following(waiting.signal)
  server.last.drop()
  await pass(100)
  waiting.abort()
  await pass()
  expect(other.how).toBe('stopped')
  expect(server.streams).toHaveLength(2)
  // nothing is left behind
  expect(vi.getTimerCount()).toBe(0)
})
