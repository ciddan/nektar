import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import type { Msg, StoredConv } from './conv-types'
import { eventServer, refusal } from './event-streams.test-server'
import type { QueuedMsg } from './turns-api'

let server = eventServer()

const { joinTurn, noteArrived, submit } = await import('./chat.svelte')
const { fromStored } = await import('./conv-tree')
const { store } = await import('./convs.svelte')
const { queue } = await import('./queue.svelte')
const { settings } = await import('./settings.svelte')
const { chat, turnSettings } = await import('./turn-state.svelte')

const message = (id: string, parent: string | null, more: Partial<Msg> = {}): Msg => ({
  id,
  parent,
  created: Number(id.slice(1)),
  role: id.startsWith('q') ? 'user' : 'assistant',
  content: id,
  ...more,
})

const written = (id: string, parent: string) => message(id, parent, { finish: 'stop' })
/** a reply the server has just begun */
const begun = (id: string, parent: string) =>
  message(id, parent, { content: '', finish: 'running' })

/** a message waiting in the queue after `after` */
const queued = (id: string, after: string): QueuedMsg => ({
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
})

const conversation = (messages: Msg[]): StoredConv => ({
  id: 'c',
  title: 'Chat',
  created: 1,
  updated: 1,
  promptId: null,
  leaf: messages.at(-1)?.id,
  messages,
})

/** Time goes by, and what waited for it is done, each step of it after the one before. */
async function pass(ms = 0) {
  await vi.advanceTimersByTimeAsync(ms)
  for (let step = 0; step < 20; step++) await vi.advanceTimersByTimeAsync(0)
}

/** the turns the page followed, in order */
const followed = () => server.streams.map((s) => s.path.split('/')[2])

/** The events of a reply written at once, to its end. */
async function writes(reply: Msg, words: string) {
  const { last } = server
  last.send({ type: 'start', reply, model: 'm', web: false }, 1)
  last.send({ type: 'content', text: words }, 2)
  last.send({ type: 'end', reply: { ...reply, content: words, finish: 'stop' } }, 3)
  await pass()
}

/** The open chat, on the page and on the server. */
function open(messages: Msg[]) {
  const stored = conversation(messages)
  server.answers['GET /store/conversations/c'] = () => stored
  store.cur = fromStored(structuredClone(stored))
  return stored
}

const contents = () => store.cur?.messages.map((m) => m.content)

/** The user sends a message, and the server begins turn `turn` with it. */
async function sends(text: string, turn: string) {
  server.answers['POST /turns'] = () => ({ turn })
  void submit(text)
  await pass()
}

beforeEach(() => {
  vi.useFakeTimers()
  server = eventServer()
  server.answers['GET /store/conversations'] = () => []
  server.answers['GET /queue'] = () => []
  settings.model = 'm'
  queue.items = []
})

afterEach(async () => {
  // every turn a test began is over, so that the next begins with none
  server.gone = true
  for (const stream of server.streams) stream.close()
  await pass(10_000)
  expect(chat.busy).toBe(false)
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

test('a note’s answer is followed once the page’s own reply has ended, however long that takes', async () => {
  open([])
  await sends('a slow one', 'slow')
  const reply = store.cur?.messages.at(-1) as Msg
  void noteArrived('c', message('q8', reply.id, { event: 'picture' }), begun('a9', 'q8'), 'picture')
  await pass(20_000)
  expect(followed()).toEqual(['slow'])
  // the note shows at once, and its answer is still to be written
  expect(contents()?.slice(-2)).toEqual(['q8', ''])
  await writes(reply, 'done')
  expect(followed()).toEqual(['slow', 'picture'])
  await writes(begun('a9', 'q8'), 'a fine picture')
  expect(contents()).toEqual(['a slow one', 'done', 'q8', 'a fine picture'])
  expect(chat.busy).toBe(false)
})

test('a queued message’s reply is followed though the user sent another as it began', async () => {
  open([])
  await sends('first', 'one')
  const first = store.cur?.messages.at(-1) as Msg
  const stream = server.last
  await writes(first, 'one')
  // the server has begun the queued one, and the page hears of it only after the user has sent
  // another, which the server takes its time to refuse
  let refuse = () => {}
  server.answers['POST /turns'] = () =>
    new Promise((resolve) => (refuse = () => resolve(refusal(409, 'Nektar is answering.'))))
  const waiting: object[] = []
  server.answers['GET /queue'] = () => waiting
  server.answers['POST /queue'] = (sent) => {
    const { message: asked } = sent as { message: object }
    const kept = { ...asked, conversation: 'c', created: 1, held: false, ahead: false }
    waiting.push(kept)
    return kept
  }
  void submit('third')
  await pass()
  const question = message('q5', first.id, { content: 'second' })
  stream.send(
    { type: 'next', conversation: 'c', question, reply: begun('a6', 'q5'), turn: 'two' },
    4,
  )
  await pass(4000)
  expect(followed()).toEqual(['one'])
  refuse()
  await pass()
  expect(followed()).toEqual(['one', 'two'])
  await writes(begun('a6', 'q5'), 'two')
  expect(contents()).toEqual(['first', 'one', 'second', 'two'])
  expect(queue.items.map((q) => q.content)).toEqual(['third'])
})

test('a turn the server lists before its question is saved is followed once it is', async () => {
  const before = [message('q1', null), written('a2', 'q1')]
  const stored = open(before)
  server.answers['GET /turns'] = () => [
    { turn: 'early', kind: 'send', conversation: 'c', reply: 'a4', first: 'a4', running: true },
  ]
  void joinTurn(store.cur as NonNullable<typeof store.cur>)
  await pass(20_000)
  expect(chat.busy).toBe(false)
  // saved at last, and the turn has its first event
  stored.messages = [...before, message('q3', 'a2'), begun('a4', 'q3')]
  server.last.send({ type: 'start', reply: begun('a4', 'q3'), model: 'm', web: false }, 1)
  await pass()
  expect(chat.busy).toBe(true)
  await writes(begun('a4', 'q3'), 'here')
  expect(contents()).toEqual(['q1', 'a2', 'q3', 'here'])
})

test('a turn the page learns of twice is followed once', async () => {
  open([message('q1', null), written('a2', 'q1')])
  const note = message('q3', 'a2', { event: 'picture' })
  void noteArrived('c', note, begun('a4', 'q3'), 'twice')
  void noteArrived('c', note, begun('a4', 'q3'), 'twice')
  await pass()
  await writes(begun('a4', 'q3'), 'look')
  // and the server still lists it
  server.answers['GET /turns'] = () => [
    { turn: 'twice', kind: 'event', conversation: 'c', reply: 'a4', first: 'a4', running: true },
  ]
  await joinTurn(store.cur as NonNullable<typeof store.cur>)
  await pass(5000)
  expect(followed()).toEqual(['twice'])
  expect(contents()).toEqual(['q1', 'a2', 'q3', 'look'])
})

test('the pieces of a reply are joined as they come, each space and line kept', async () => {
  open([])
  await sends('write', 'pieces')
  const reply = store.cur?.messages.at(-1) as Msg
  const pieces = ['Two', ' ', 'words', ',\n', '\n', '  indented', ' ']
  server.last.send({ type: 'start', reply: begun(reply.id, 'q'), model: 'm', web: false }, 1)
  for (const [n, text] of pieces.entries()) server.last.send({ type: 'content', text }, n + 2)
  for (const text of [' so', ' then ']) server.last.send({ type: 'reasoning', text }, 20)
  await pass()
  // before the end of the turn puts the server's copy in its place, which would hide a lost piece
  expect(chat.busy).toBe(true)
  expect(reply.content).toBe(pieces.join(''))
  expect(reply.reasoning).toBe(' so then ')
  await writes(reply, 'as saved')
})

test('a reply that starts over drops what the page had of it', async () => {
  open([])
  await sends('write', 'over')
  const reply = store.cur?.messages.at(-1) as Msg
  const start = { ...begun(reply.id, 'q'), parent: reply.parent }
  const { last } = server
  last.send({ type: 'start', reply: start, model: 'm', web: false }, 1)
  last.send({ type: 'content', text: 'half' }, 2)
  last.send({ type: 'reply', fields: { sources: [], error: 'the connection broke' } }, 3)
  last.send({ type: 'start', reply: start, model: 'm', web: false }, 4)
  last.send({ type: 'content', text: 'whole' }, 5)
  await pass()
  expect(reply.content).toBe('whole')
  expect(reply).not.toHaveProperty('sources')
  expect(reply).not.toHaveProperty('error')
  await writes(reply, 'whole')
})

test('a steered reply ends as saved, and goes on after what the user wrote', async () => {
  open([])
  await sends('a long task', 'steered')
  const reply = store.cur?.messages.at(-1) as Msg
  const { last } = server
  last.send({ type: 'start', reply: { ...reply }, model: 'm', web: false }, 1)
  last.send({ type: 'content', text: 'so far' }, 2)
  const ended = { ...reply, content: 'so far', finish: 'steered' }
  const steers = message('q8', reply.id, { content: 'shorter' })
  queue.conv = 'c'
  queue.items = [queued('q8', reply.id), queued('later', reply.id)]
  last.send({ type: 'steer', ended, messages: [steers], reply: begun('a9', 'q8') }, 3)
  last.send({ type: 'content', text: 'short' }, 4)
  await pass()
  expect(contents()).toEqual(['a long task', 'so far', 'shorter', 'short'])
  // what else waited follows the reply it goes on as
  expect(queue.items.map((q) => [q.id, q.after])).toEqual([['later', 'a9']])
  await writes(begun('a9', 'q8'), 'short')
})

test('a turn the server lost leaves its reply as it was saved, cut off', async () => {
  const stored = open([])
  await sends('write', 'lost')
  const reply = store.cur?.messages.at(-1) as Msg
  server.last.send({ type: 'start', reply: { ...reply }, model: 'm', web: false }, 1)
  server.last.send({ type: 'content', text: 'seen' }, 2)
  await pass()
  stored.messages = [{ ...reply, content: 'seen and saved', finish: 'running' }]
  server.gone = true
  server.last.drop()
  await pass(1000)
  expect(reply).toMatchObject({ content: 'seen and saved', finish: 'incomplete' })
  expect(chat.busy).toBe(false)
})
