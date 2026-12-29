import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import type { Msg, StoredConv } from './conv-types'
import { eventServer, refusal } from './event-streams.test-server'
import type { QueuedMsg } from './turns-api'

let server = eventServer()

const { joinTurn, noteArrived, submit } = await import('./chat.svelte')
const { fromStored } = await import('./conv-tree')
const { store } = await import('./convs.svelte')
const { composer } = await import('./drafts.svelte')
const { loadQueue, queue } = await import('./queue.svelte')
const { settings } = await import('./settings.svelte')
const { saveErrors } = await import('./store-writes.svelte')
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

const pass = (ms: number) => vi.advanceTimersByTimeAsync(ms)

/** The page comes to where `check` holds, however many steps it takes to; no time goes by. */
async function until(check: () => void) {
  for (let step = 0; ; step++) {
    try {
      return check()
    } catch (why) {
      if (step === 1000) throw why
    }
    await pass(0)
  }
}

/** the turns the page followed, in order */
const followed = () => server.streams.map((s) => s.path.split('/')[2])

/** The events of a reply written at once, to its end. */
async function writes(reply: Msg, words: string) {
  const { last } = server
  last.send({ type: 'start', reply, model: 'm', web: false }, 1)
  last.send({ type: 'content', text: words }, 2)
  last.send({ type: 'end', reply: { ...reply, content: words, finish: 'stop' } }, 3)
  await until(() => {
    const shown = store.cur?.messages.find((m) => m.id === reply.id)
    expect(shown).toMatchObject({ content: words, finish: 'stop' })
  })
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
  await until(() => expect(followed().at(-1)).toBe(turn))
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
  await until(() => expect(chat.busy).toBe(false))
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
  await until(() => expect(followed()).toEqual(['slow', 'picture']))
  await writes(begun('a9', 'q8'), 'a fine picture')
  expect(contents()).toEqual(['a slow one', 'done', 'q8', 'a fine picture'])
  await until(() => expect(chat.busy).toBe(false))
})

/** The user sends "third" just as the server has begun the message queued before it, "second", as
 * turn `turn`, which the page hears of only then. The server takes its time to refuse the question
 * (`refuse`), and `queues` answers it being queued instead. */
async function sendsAsAnotherBegins(turn: string, queues: (asked: object) => unknown) {
  open([])
  await sends('first', 'before-' + turn)
  const first = store.cur?.messages.at(-1) as Msg
  const stream = server.last
  await writes(first, 'one')
  let refuse: (() => void) | undefined
  server.answers['POST /turns'] = () =>
    new Promise((resolve) => (refuse = () => resolve(refusal(409, 'Nektar is answering.'))))
  server.answers['POST /queue'] = (sent) => queues((sent as { message: object }).message)
  await until(() => expect(chat.busy).toBe(false))
  void submit('third')
  await until(() => expect(refuse).toBeDefined())
  const question = message('q5', first.id, { content: 'second' })
  stream.send({ type: 'next', conversation: 'c', question, reply: begun('a6', 'q5'), turn }, 4)
  await pass(4000)
  expect(followed()).toEqual(['before-' + turn])
  refuse?.()
  await until(() => expect(followed()).toEqual(['before-' + turn, turn]))
}

test('a queued message’s reply is followed though the user sent another as it began', async () => {
  const waiting: object[] = []
  server.answers['GET /queue'] = () => waiting
  await sendsAsAnotherBegins('two', (asked) => {
    const kept = { ...asked, conversation: 'c', created: 1, held: false, ahead: false }
    waiting.push(kept)
    return kept
  })
  await writes(begun('a6', 'q5'), 'two')
  expect(contents()).toEqual(['first', 'one', 'second', 'two'])
  await until(() => expect(queue.items.map((q) => q.content)).toEqual(['third']))
})

test('a question refused after another chat was opened is queued in its own', async () => {
  open([message('q1', null), written('a2', 'q1')])
  const asked = store.cur
  let refuse: (() => void) | undefined
  server.answers['POST /turns'] = () =>
    new Promise((resolve) => (refuse = () => resolve(refusal(409, 'Nektar is answering.'))))
  const sent: unknown[] = []
  let keep = () => {}
  server.answers['POST /queue'] = (ask) => {
    sent.push(ask)
    const kept = { ...(ask as { message: object }).message, conversation: 'c' }
    return new Promise((resolve) => (keep = () => resolve(kept)))
  }
  void submit('mine')
  await until(() => expect(refuse).toBeDefined())
  const other = [message('q8', null), written('a9', 'q8')]
  store.cur = fromStored({ ...conversation(other), id: 'other', title: 'Other' })
  await loadQueue()
  refuse?.()
  await until(() => expect(sent).toHaveLength(1))
  expect(sent[0]).toMatchObject({
    conversation: { id: 'c', title: 'Chat' },
    message: { after: 'a2', content: 'mine' },
  })
  // and the open chat shows nothing of it
  await until(() => expect(chat.busy).toBe(false))
  expect(queue).toMatchObject({ conv: 'other', items: [] })
  expect(contents()).toEqual(['q8', 'a9'])
  expect(asked?.messages.map((m) => m.id)).toEqual(['q1', 'a2'])
  // until its own is open again
  store.cur = asked
  await loadQueue()
  server.answers['GET /queue'] = () => [queued('q3', 'a2')]
  keep()
  await until(() => expect(queue).toMatchObject({ conv: 'c', items: [{ id: 'q3' }] }))
})

test('a question that can’t be queued doesn’t end the turn followed by then', async () => {
  let refuse: (() => void) | undefined
  await sendsAsAnotherBegins(
    'alone',
    () => new Promise((resolve) => (refuse = () => resolve(refusal(500, 'The disk is full.')))),
  )
  server.answering = 'c'
  refuse?.()
  // the question and why it wasn't answered are beside the turn's, whose reply is written on
  const beside = () => store.cur?.branches.map((m) => [m.content, m.error])
  await until(() =>
    expect(beside()).toEqual([
      ['third', undefined],
      ['', 'Error: Nektar is answering.'],
    ]),
  )
  expect(chat.busy).toBe(true)
  expect(contents()).toEqual(['first', 'one', 'second', ''])
  // and the user is told
  await until(() => expect(composer.said).toContain('The disk is full.'))
  // the server goes on with its queue once that reply is written
  server.answers['GET /turns'] = () => [
    { turn: 'next', kind: 'compact', conversation: 'c', reply: '', first: '', running: true },
  ]
  await writes(begun('a6', 'q5'), 'two')
  await until(() => expect(chat.busy).toBe(false))
  await pass(3000)
  const puts = () =>
    vi
      .mocked(fetch)
      .mock.calls.filter(([, init]) => init?.method === 'PUT')
      .map(([path, init]) => ({ path: String(path), body: JSON.parse(init?.body as string) }))
  expect(puts()).toEqual([])
  // then the page saves its own two, and not the reply the server wrote, nor a branch to show
  server.answering = ''
  server.answers['GET /turns'] = () => []
  await pass(1000)
  const ids = store.cur?.branches.map((m) => m.id) ?? []
  await until(() => expect(puts()).toHaveLength(3))
  expect(puts().map(({ path }) => path.split('/messages/')[1])).toEqual([undefined, ...ids])
  expect(puts()[0]?.body).not.toHaveProperty('leaf')
  expect(saveErrors.size).toBe(0)
})

test('a turn the server lists before its question is saved is followed once it is', async () => {
  const before = [message('q1', null), written('a2', 'q1')]
  const stored = open(before)
  server.answers['GET /turns'] = () => [
    { turn: 'early', kind: 'send', conversation: 'c', reply: 'a4', first: 'a4', running: true },
  ]
  void joinTurn(store.cur as NonNullable<typeof store.cur>)
  await until(() => expect(followed()).toEqual(['early']))
  await pass(20_000)
  expect(chat.busy).toBe(false)
  // saved at last, and the turn has its first event
  stored.messages = [...before, message('q3', 'a2'), begun('a4', 'q3')]
  server.last.send({ type: 'start', reply: begun('a4', 'q3'), model: 'm', web: false }, 1)
  await until(() => expect(chat.busy).toBe(true))
  await until(() => expect(followed()).toEqual(['early', 'early']))
  await writes(begun('a4', 'q3'), 'here')
  expect(contents()).toEqual(['q1', 'a2', 'q3', 'here'])
})

test('a turn the page learns of twice is followed once', async () => {
  open([message('q1', null), written('a2', 'q1')])
  const note = message('q3', 'a2', { event: 'picture' })
  void noteArrived('c', note, begun('a4', 'q3'), 'twice')
  void noteArrived('c', note, begun('a4', 'q3'), 'twice')
  await until(() => expect(followed()).toEqual(['twice']))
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
  // before the end of the turn puts the server's copy in its place, which would hide a lost piece
  await until(() => expect(reply.reasoning).toBe(' so then '))
  expect(chat.busy).toBe(true)
  expect(reply.content).toBe(pieces.join(''))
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
  await until(() => expect(reply.content).toBe('whole'))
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
  await until(() => expect(contents()).toEqual(['a long task', 'so far', 'shorter', 'short']))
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
  await until(() => expect(reply.content).toBe('seen'))
  stored.messages = [{ ...reply, content: 'seen and saved', finish: 'running' }]
  server.gone = true
  server.last.drop()
  await pass(1000)
  await until(() => expect(chat.busy).toBe(false))
  expect(reply).toMatchObject({ content: 'seen and saved', finish: 'incomplete' })
})
