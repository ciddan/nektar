import { flushSync } from 'svelte'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import type { Msg, StoredConv } from './conv-types'
import { eventServer } from './event-streams.test-server'
import type { QueuedMsg } from './turns-api'

let server = eventServer()

const { fromStored } = await import('./conv-tree')
const { store } = await import('./convs.svelte')
const { queue } = await import('./queue.svelte')
const { watchQueue } = await import('./queue-watch.svelte')
const { chat, turnSettings } = await import('./turn-state.svelte')

const question: Msg = { id: 'q1', parent: null, created: 1, role: 'user', content: 'q1' }
const saved: StoredConv = {
  id: 'c',
  title: 'Chat',
  created: 1,
  updated: 1,
  promptId: null,
  leaf: 'q1',
  messages: [question],
}
const waiting: QueuedMsg = {
  id: 'q3',
  after: 'q1',
  conversation: 'c',
  created: 1,
  held: false,
  ahead: false,
  steer: false,
  content: 'q3',
  skill: null,
  settings: turnSettings(),
}

const pass = (ms = 0) => vi.advanceTimersByTimeAsync(ms)

/** how many times the page has read the queue */
let reads = 0
let stopWatching = () => {}

beforeEach(() => {
  vi.useFakeTimers()
  server = eventServer()
  reads = 0
  server.answers['GET /store/conversations'] = () => []
  server.answers['GET /store/conversations/c'] = () => saved
  server.answers['GET /turns'] = () => []
  server.answers['GET /queue'] = () => {
    reads++
    return [waiting]
  }
  store.cur = fromStored(structuredClone(saved))
  queue.conv = 'c'
  queue.items = [{ ...waiting }]
  stopWatching = $effect.root(watchQueue)
  flushSync()
})

afterEach(async () => {
  stopWatching()
  server.gone = true
  for (const stream of server.streams) stream.close()
  await pass(60_000)
  expect(chat.busy).toBe(false)
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

/** The server lists a turn whose question it hasn't saved. */
const lists = (turn: string) => {
  server.answers['GET /turns'] = () => [
    { turn, kind: 'send', conversation: 'c', reply: 'a4', first: 'a4', running: true },
  ]
}

/** `ms` go by, in which every stream still read says it's there, and nothing else. */
async function onlyThere(ms: number) {
  for (let gone = 0; gone < ms; gone += 1000) {
    for (const stream of server.streams) if (!stream.aborted) stream.comment()
    await pass(1000)
  }
}

test('the queue is looked at again after a turn that never began', async () => {
  lists('lost')
  await pass(1000)
  expect(server.streams).toHaveLength(1)
  // the server forgets the turn, without a word to those who read its events
  server.answers['GET /turns'] = () => []
  server.gone = true
  await onlyThere(10_000)
  const before = reads
  await pass(3000)
  expect(reads).toBe(before + 3)
})

test('a look that never returns is given up on, and the next one looks', async () => {
  // a turn that is listed for ever, and has no events
  lists('stuck')
  await pass(1000)
  expect(reads).toBe(1)
  await onlyThere(60_000)
  expect(reads).toBeGreaterThan(1)
  // each look has let go of the stream it read
  expect(server.streams.filter((s) => !s.aborted).length).toBeLessThanOrEqual(1)

  // and a request that is never answered
  let asked = 0
  server.answers['GET /queue'] = () => {
    asked++
    return new Promise(() => {})
  }
  await onlyThere(120_000)
  expect(asked).toBeGreaterThan(1)
})
