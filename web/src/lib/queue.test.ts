import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import type { Msg } from './conv-types'
import { eventServer, refusal } from './event-streams.test-server'
import type { QueuedMsg } from './turns-api'

let server = eventServer()

const { fromStored } = await import('./conv-tree')
const { store } = await import('./convs.svelte')
const { canSteer, enqueue, followSteered, loadQueue, queue, shownQueue, steering, waitsForReply } =
  await import('./queue.svelte')
const { settings } = await import('./settings.svelte')
const { chat, turnSettings } = await import('./turn-state.svelte')

const message = (id: string, parent: string | null, created: number): Msg => ({
  id,
  parent,
  created,
  role: id.startsWith('q') ? 'user' : 'assistant',
  content: id,
})

/** a message waiting after `after`, that steers */
const waiting = (id: string, after: string | null, more: Partial<QueuedMsg> = {}): QueuedMsg => ({
  id,
  after,
  conversation: 'c',
  created: 1,
  held: false,
  ahead: false,
  steer: true,
  content: id,
  skill: null,
  settings: turnSettings(),
  ...more,
})

const ids = (items: QueuedMsg[]) => items.map((q) => q.id)

beforeEach(() => {
  server = eventServer()
  settings.model = 'm'
  settings.web = false
  // reply a2 is being written, and a3 was written before it, on another branch
  store.cur = fromStored({
    id: 'c',
    title: 'Chat',
    created: 1,
    updated: 1,
    promptId: null,
    leaf: 'a2',
    messages: [message('q1', null, 1), message('a3', 'q1', 2), message('a2', 'q1', 3)],
  })
  store.answering = store.cur
  chat.busy = true
  chat.replying = true
  chat.writtenWith = { model: 'm', web: false }
  queue.conv = 'c'
  queue.items = []
})

afterEach(() => {
  chat.busy = false
  chat.replying = false
  chat.writtenWith = null
  store.answering = null
  store.cur = null
  vi.unstubAllGlobals()
})

test('the queue shown is the shown branch’s, in its order', () => {
  queue.items = [waiting('x', 'a3'), waiting('y', 'a2'), waiting('first', null), waiting('z', 'q1')]
  expect(ids(shownQueue())).toEqual(['y', 'first', 'z'])
  queue.conv = 'another'
  expect(shownQueue()).toEqual([])
})

test.each<[string, Partial<QueuedMsg>]>([
  ['follows another reply', { after: 'a3' }],
  ['is held', { held: true }],
  ['goes now', { ahead: true }],
  ['is an edit', { edits: 'q1' }],
  ['has a skill', { skill: 's' }],
  ['is for another model', { settings: { ...turnSettings(), model: 'other' } }],
  ['searches the web, as the reply doesn’t', { settings: { ...turnSettings(), web: true } }],
])('a message can’t steer the reply when it %s', (_, more) => {
  const plain = waiting('x', 'a2', { settings: { ...turnSettings(), model: 'm', web: false } })
  expect(canSteer(plain)).toBe(true)
  expect(canSteer({ ...plain, ...more })).toBe(false)
})

test('nothing steers a summary, nor a reply in another chat', () => {
  const x = waiting('x', 'a2')
  chat.replying = false
  expect(canSteer(x)).toBe(false)
  chat.replying = true
  store.answering = null
  chat.busy = false
  expect(canSteer(x)).toBe(false)
  expect(waitsForReply(x)).toBe(false)
})

test('messages steer in their order, up to the first the reply can’t take', () => {
  queue.items = [
    waiting('one', 'a2'),
    waiting('waits', 'a2', { steer: false }),
    waiting('two', 'a2'),
    waiting('with a skill', 'a2', { skill: 's' }),
    waiting('three', 'a2'),
  ]
  expect([...steering()]).toEqual(['one', 'two'])
})

test('what waits after a steered reply follows the reply it goes on as', () => {
  queue.items = [waiting('x', 'a2'), waiting('y', 'a3'), waiting('z', null)]
  followSteered('a2', 'a9')
  expect(queue.items.map((q) => q.after)).toEqual(['a9', 'a3', null])
})

test('the queue read again keeps a message still on its way to the server, after what it has', async () => {
  chat.busy = false
  store.answering = null
  let asked = false
  let arrive = () => {}
  let kept: QueuedMsg[] = [waiting('other', 'a2')]
  server.answers['GET /queue'] = () => kept
  server.answers['POST /queue'] = () => {
    asked = true
    return new Promise<void>((resolve) => (arrive = resolve))
  }
  const queued = enqueue('mine', {}, null)
  await loadQueue()
  expect(queue.items.map((q) => q.content)).toEqual(['other', 'mine'])
  // the server has it: it is there once
  const mine = queue.items[1] as QueuedMsg
  kept = [...kept, { ...mine }]
  await loadQueue()
  expect(queue.items.map((q) => q.content)).toEqual(['other', 'mine'])
  await vi.waitFor(() => expect(asked).toBe(true))
  arrive()
  await queued
})

test('a message that couldn’t be queued is taken out again, and says why', async () => {
  chat.busy = false
  store.answering = null
  server.answers['POST /queue'] = () => refusal(400, 'The queue is full.')
  expect(await enqueue('mine', {}, null)).toBe("Couldn't queue the message: The queue is full.")
  expect(queue.items).toEqual([])
})
