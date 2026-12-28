// `hasWrites` (store-writes.svelte.ts): what holds back a read of the server's copy, which would
// be older than a change still on its way (settings-sync.svelte.ts, chat-catch-up.svelte.ts).
import { expect, test, vi } from 'vitest'
import {
  afterAllWrites,
  flushWrites,
  hasWrites,
  queueWrite,
  saveErrors,
} from './store-writes.svelte'

/** A write that ends when told to. */
function write() {
  let end!: { ok: () => void; fail: (why: string) => void }
  const run = () =>
    new Promise<void>((resolve, reject) => {
      end = { ok: resolve, fail: (why) => reject(new Error(why)) }
    })
  return { work: { label: 'it', run }, end: () => end }
}

test('an entry has writes while one waits for its delay or is being sent, and none once saved', async () => {
  vi.useFakeTimers()
  const { work, end } = write()
  expect(hasWrites('limits')).toBe(false)
  queueWrite('limits', work, { delay: 250 })
  expect(hasWrites('limits')).toBe(true)
  vi.advanceTimersByTime(250)
  vi.useRealTimers()
  // being sent
  expect(hasWrites('limits')).toBe(true)
  expect(hasWrites('another')).toBe(false)
  end().ok()
  await vi.waitFor(() => expect(hasWrites('limits')).toBe(false))
})

test('a write that failed is still one to make', async () => {
  const { work, end } = write()
  queueWrite('theme', work)
  end().fail('no network')
  await vi.waitFor(() => expect(saveErrors.has('theme')).toBe(true))
  expect(hasWrites('theme')).toBe(true)
  // tried again, and saved
  flushWrites()
  end().ok()
  await afterAllWrites()
  expect(hasWrites('theme')).toBe(false)
  expect(saveErrors.size).toBe(0)
})
