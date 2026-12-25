import { afterEach, expect, test, vi } from 'vitest'
import { afterAllWrites, queueWrite, saveErrors, sendWritesLeaving } from './store-writes.svelte'

afterEach(() => vi.useRealTimers())

/** A write that ends when told to, and what was started, in order. */
function writes() {
  const started: string[] = []
  const end = new Map<string, { ok: () => void; fail: (why: string) => void }>()
  const work = (name: string) => ({
    label: name,
    run: () => {
      started.push(name)
      return new Promise<void>((resolve, reject) => {
        end.set(name, { ok: resolve, fail: (why) => reject(new Error(why)) })
      })
    },
  })
  return { started, end, work }
}

test('writes go one after another', async () => {
  const { started, end, work } = writes()
  queueWrite('chat', work('first'))
  queueWrite('chat', work('second'))
  expect(started).toEqual(['first'])
  end.get('first')!.ok()
  await vi.waitFor(() => expect(started).toEqual(['first', 'second']))
  end.get('second')!.ok()
  await afterAllWrites()
})

test('leaving the page sends what waits: behind a write being saved, or for its delay', async () => {
  vi.useFakeTimers()
  const { started, end, work } = writes()
  queueWrite('skill', work('made'), { replace: true })
  queueWrite('skill', work('renamed'), { replace: true, delay: 250 })
  queueWrite('chat', work('summary'))
  queueWrite('chat', work('message'))
  expect(started).toEqual(['made', 'summary'])
  // at once: nothing runs in the page after it
  sendWritesLeaving()
  expect(started).toEqual(['made', 'summary', 'renamed', 'message'])
  vi.useRealTimers()
  for (const one of end.values()) one.ok()
  await afterAllWrites()
  // each was sent once
  expect(started).toHaveLength(4)
  expect(saveErrors.size).toBe(0)
})

test('a page shown again after it was left keeps what failed, and saves what came since', async () => {
  const { started, end, work } = writes()
  queueWrite('chat', work('summary'))
  queueWrite('chat', work('message'))
  sendWritesLeaving()
  queueWrite('chat', work('later'))
  expect(started).toEqual(['summary', 'message'])
  end.get('message')!.fail('no network')
  await vi.waitFor(() => expect(saveErrors.get('chat')).toBe('Couldn’t save message. no network'))
  end.get('summary')!.ok()
  await vi.waitFor(() => expect(started).toEqual(['summary', 'message', 'message']))
  end.get('message')!.ok()
  await vi.waitFor(() => expect(started.at(-1)).toBe('later'))
  end.get('later')!.ok()
  await afterAllWrites()
  expect(saveErrors.size).toBe(0)
})
