import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import type { ConvSummary, StoredConv } from './conv-types'

const api = vi.hoisted(() => ({
  binConversation: vi.fn(),
  getConversation: vi.fn(),
  getConversations: vi.fn(),
  markRead: vi.fn(),
  putConversation: vi.fn(),
  removeDraft: vi.fn(),
}))
vi.mock('./store-api', async (actual) => ({ ...(await actual<object>()), ...api }))

const {
  chooseReasoning,
  openConv,
  newConv,
  refreshConversations,
  renameConversation,
  renameListed,
  shownConversations,
  store,
} = await import('./convs.svelte')
const { afterAllWrites } = await import('./store-writes.svelte')

const summary = (id: string, updated: number, title = id): ConvSummary => ({
  id,
  title,
  created: 1,
  updated,
  promptId: null,
})
const stored = (id: string): StoredConv => ({
  ...summary(id, 1),
  leaf: 'q',
  messages: [{ id: 'q', parent: null, created: 1, role: 'user', content: 'pansies' }],
})

/** Answers a request of `api`'s when the test says so. */
function later<T>(ask: { mockReturnValueOnce: (value: Promise<T>) => unknown }) {
  let resolve: (value: T) => void = () => {}
  ask.mockReturnValueOnce(new Promise((settle) => (resolve = settle)))
  return { resolve }
}

const listed = () => shownConversations().map((c) => c.id)

beforeEach(() => {
  api.markRead.mockResolvedValue(undefined)
  api.getConversations.mockResolvedValue([])
})

afterEach(() => {
  store.convs = []
  store.cur = null
  store.answering = null
  store.query = ''
  vi.resetAllMocks()
})

test('the list is the newest first, with the open chat on top until the server lists it', async () => {
  api.getConversations.mockResolvedValue([summary('old', 1), summary('new', 5), summary('b', 5)])
  await refreshConversations()
  expect(listed()).toEqual(['b', 'new', 'old'])
  const { id } = newConv()
  expect(listed()).toEqual([id, 'b', 'new', 'old'])
  api.getConversations.mockResolvedValue([summary('new', 5), summary(id, 3)])
  await refreshConversations()
  expect(listed()).toEqual(['new', id])
})

test('a search lists the open chat only when it has the words', async () => {
  api.getConversation.mockResolvedValue(stored('garden'))
  await openConv('garden')
  await refreshConversations('PANS')
  expect(listed()).toEqual(['garden'])
  await refreshConversations('roses')
  expect(listed()).toEqual([])
})

test('of two searches, the later one’s list is shown, whichever is answered last', async () => {
  const first = later<ConvSummary[]>(api.getConversations)
  const second = later<ConvSummary[]>(api.getConversations)
  const both = [refreshConversations('r'), refreshConversations('ro')]
  second.resolve([summary('roses', 1)])
  first.resolve([summary('rain', 1)])
  await Promise.all(both)
  expect(listed()).toEqual(['roses'])
})

test('of two chats opened, the later one is shown, whichever is read last', async () => {
  const slow = later<StoredConv>(api.getConversation)
  const quick = later<StoredConv>(api.getConversation)
  const both = [openConv('slow'), openConv('quick')]
  quick.resolve(stored('quick'))
  slow.resolve(stored('slow'))
  await Promise.all(both)
  expect(store.cur?.id).toBe('quick')
  expect(store.loading).toBe(false)
})

test('a new chat isn’t taken over by one still being opened', async () => {
  const slow = later<StoredConv>(api.getConversation)
  const opening = openConv('slow')
  const { id } = newConv()
  slow.resolve(stored('slow'))
  await opening
  expect(store.cur?.id).toBe(id)
})

test('a rename from the list sends none of the options another page may have changed', async () => {
  const listed = {
    ...summary('herbs', 1),
    reasoning: 'low',
    speak: false,
    memories: false,
  } as const
  api.getConversations.mockResolvedValue([listed])
  await refreshConversations()
  renameListed('herbs', ' Thyme ')
  await afterAllWrites()
  expect(api.putConversation.mock.lastCall).toEqual([
    { ...summary('herbs', 1, 'Thyme'), projectId: null },
  ])
})

test('nor does a rename of the open chat, by either way, though a change to one sends it', async () => {
  api.getConversation.mockResolvedValue({ ...stored('soil'), reasoning: 'low', memories: true })
  await openConv('soil')
  const sent = (title: string) => ({ ...summary('soil', 1, title), projectId: null })
  renameConversation('Loam')
  await afterAllWrites()
  expect(api.putConversation.mock.lastCall).toEqual([sent('Loam')])
  renameListed('soil', 'Clay')
  await afterAllWrites()
  expect(api.putConversation.mock.lastCall).toEqual([sent('Clay')])
  chooseReasoning('high')
  await afterAllWrites()
  expect(api.putConversation.mock.lastCall).toMatchObject([{ reasoning: 'high', memories: true }])
})
