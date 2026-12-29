import { flushSync } from 'svelte'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import type { Msg, StoredConv } from './conv-types'
import { eventServer, refusal } from './event-streams.test-server'
import type { QueuedMsg } from './turns-api'

let server = eventServer()

const { fromStored } = await import('./conv-tree')
const { store } = await import('./convs.svelte')
const { composer } = await import('./drafts.svelte')
const { loadQueue, queue, resumeQueue, sendNow } = await import('./queue.svelte')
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

test.each(['Resume', 'Send'])(
  '%s is followed though the server is slow to hear of it',
  async (how) => {
    const held = { ...waiting, held: true }
    queue.items = [held]
    server.answers['GET /queue'] = () => [held]
    let hear = () => {}
    const heard = () => new Promise((resolve) => (hear = () => resolve(null)))
    server.answers['POST /queue/resume'] = heard
    server.answers['POST /queue/q3/send'] = heard
    void (how === 'Resume' ? resumeQueue('q1', 'resume') : sendNow(queue.items[0]!))
    // the queue is read meanwhile, as the server still has it
    await pass(5000)
    const shown = how === 'Resume' ? { held: false } : { ahead: true }
    expect(queue.items).toMatchObject([shown])
    // heard at last: the server sends the message, and has it no longer in the queue
    const sent: Msg = { ...question, id: 'q3', parent: 'q1', created: 3, content: 'sent' }
    server.answers['GET /queue'] = () => []
    server.answers['GET /store/conversations/c'] = () => ({ ...saved, messages: [question, sent] })
    hear()
    await pass(2000)
    expect(store.cur?.messages.map((m) => m.content)).toEqual(['q1', 'sent'])
  },
)

test('a queue read before it was resumed doesn’t show it held again', async () => {
  const held = { ...waiting, held: true }
  queue.items = [held]
  let answer = () => {}
  server.answers['GET /queue'] = () =>
    new Promise((resolve) => (answer = () => resolve([{ ...held }])))
  const reading = loadQueue()
  await resumeQueue('q1', 'resume')
  answer()
  await reading
  expect(queue.items).toMatchObject([{ held: false }])
})

test.each(['Resume', 'Send'])('%s that the server never answers is given up on', async (how) => {
  const held = { ...waiting, held: true }
  queue.items = [held]
  server.answers['GET /queue'] = () => [{ ...held }]
  server.answers['POST /queue/resume'] = () => new Promise(() => {})
  server.answers['POST /queue/q3/send'] = () => new Promise(() => {})
  void (how === 'Resume' ? resumeQueue('q1', 'resume') : sendNow(queue.items[0]!))
  await pass(29_000)
  expect(queue.items).not.toMatchObject([{ held: true, ahead: false }])
  expect(composer.said).toBe('')
  await pass(2000)
  expect(queue.items).toMatchObject([{ held: true, ahead: false }])
  expect(composer.said).toBe("Couldn't change the queue: Nektar didn't answer.")
})

test('one the server refuses to resume is held again', async () => {
  const held = { ...waiting, held: true }
  queue.items = [held]
  server.answers['GET /queue'] = () => [held]
  server.answers['POST /queue/resume'] = () => refusal(500, 'The disk is full.')
  await resumeQueue('q1', 'resume')
  await pass(2000)
  expect(queue.items).toMatchObject([{ held: true }])
})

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
