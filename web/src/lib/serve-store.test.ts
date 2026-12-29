import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { serveStore } from './serve-store'
import { saveLlamaServeSettings } from './servers-api'
import type { LlamaServeSettings, ServeState } from './server-types'
import { sendWritesLeaving } from './store-writes.svelte'

interface Status {
  state: ServeState
  settings: { threads: number; voice: string }
}

const status = (threads: number, voice: string, state: ServeState = 'running'): Status => ({
  state,
  settings: { threads, voice },
})

/** A promise the test settles. */
function asked<T>() {
  let answer: (value: T) => void = () => {}
  let refuse: (why: Error) => void = () => {}
  const promise = new Promise<T>((resolve, reject) => {
    answer = resolve
    refuse = reject
  })
  return { promise, answer, refuse }
}

function store(savesApply = true) {
  const server = { status: status(4, 'nicole') as Status | null, error: '' }
  const read = vi.fn(async () => status(4, 'nicole'))
  const send = vi.fn(async (settings: Status['settings']) => ({
    ...status(4, 'nicole'),
    settings,
  }))
  const busy = vi.fn()
  const changed = vi.fn()
  const made = serveStore<Status>(server, { read, send, busy, savesApply, changed })
  return { server, read, send, busy, changed, ...made }
}

const settle = () => vi.advanceTimersByTimeAsync(0)

beforeEach(() => void vi.useFakeTimers())
afterEach(() => void vi.useRealTimers())

test.each([true, false])(
  'two quick saves are both kept (starting it again: %s)',
  async (applies) => {
    const { server, send, save } = store(applies)
    const first = asked<Status>()
    send.mockReturnValueOnce(first.promise)
    const saves = [save({ threads: 8 }), save({ voice: 'emma' })]
    await settle()
    first.answer(status(8, 'nicole'))
    await Promise.all(saves)
    expect(send.mock.lastCall).toEqual([{ threads: 8, voice: 'emma' }])
    expect(server.status?.settings).toEqual({ threads: 8, voice: 'emma' })
  },
)

test('what waits for a save is sent as the page is left, with what is on its way', async () => {
  const { server, send, save } = store()
  const first = asked<Status>()
  send.mockReturnValueOnce(first.promise)
  const saves = [save({ threads: 8 }), save({ voice: 'emma' }), save({ voice: 'bella' })]
  await settle()
  expect(send.mock.calls).toEqual([[{ threads: 8, voice: 'nicole' }]])
  // at once: nothing runs in the page after it
  sendWritesLeaving()
  expect(send.mock.lastCall).toEqual([{ threads: 8, voice: 'bella' }])
  // the page is shown again after all: each was sent once
  first.answer(status(8, 'bella'))
  await Promise.all(saves)
  sendWritesLeaving()
  expect(send).toHaveBeenCalledTimes(2)
  expect(server.status?.settings).toEqual({ threads: 8, voice: 'bella' })
})

test('the browser finishes sending the settings though the page is closed', async () => {
  const fetch = vi.fn(async (_path: string, _init: RequestInit) => new Response('{}'))
  vi.stubGlobal('fetch', fetch)
  await saveLlamaServeSettings({} as LlamaServeSettings)
  vi.unstubAllGlobals()
  expect(fetch.mock.lastCall?.[1].keepalive).toBe(true)
})

test('a change that waits isn’t sent once another overwrites it', async () => {
  const { send, save } = store()
  await Promise.all([
    save({ threads: 8 }),
    save({ voice: 'emma' }),
    save({ threads: 6 }),
    save({ voice: 'bella' }),
  ])
  expect(send.mock.calls).toEqual([
    [{ threads: 6, voice: 'nicole' }],
    [{ threads: 6, voice: 'bella' }],
  ])
})

test('a save after one that was refused doesn’t hide why, until the user makes another', async () => {
  const { server, send, save } = store()
  send.mockRejectedValueOnce(new Error('Too many threads.'))
  await Promise.all([save({ threads: 99 }), save({ voice: 'emma' })])
  expect(server.status?.settings).toEqual({ threads: 4, voice: 'emma' })
  expect(server.error).toBe('Too many threads.')
  await save({ threads: 8 })
  expect(server.error).toBe('')
})

test.each([true, false])(
  'a save after one that failed as Nektar was away is sent, or said to have failed too (%s)',
  async (applies) => {
    const { server, read, send, save, load } = store(applies)
    // Nektar is away: it can't be asked where the server stands either
    send.mockRejectedValueOnce(new Error('Failed to fetch'))
    read.mockRejectedValue(new Error('Still away'))
    const saves = [save({ threads: 8 }), save({ voice: 'emma' })]
    await load()
    await Promise.all(saves)
    expect(server.status).toBeNull()
    expect(send).toHaveBeenCalledTimes(1)
    expect(server.error).toBe('Still away')
    // and it is back by the time the next one goes
    read.mockResolvedValue(status(4, 'nicole'))
    await save({ voice: 'bella' })
    expect(send.mock.lastCall).toEqual([{ threads: 4, voice: 'bella' }])
    expect(server.status?.settings).toEqual({ threads: 4, voice: 'bella' })
    expect(server.error).toBe('')
  },
)

test('a save leaves the error of a newer failure, though it says the same as the one before', async () => {
  const { server, send, save, apply } = store()
  const refused = async () => {
    throw new Error('No room.')
  }
  await apply(refused)
  const slow = asked<Status>()
  send.mockReturnValueOnce(slow.promise)
  const saving = save({ threads: 8 })
  await settle()
  await apply(refused)
  slow.answer(status(8, 'nicole'))
  await saving
  expect(server.error).toBe('No room.')
  await save({ threads: 6 })
  expect(server.error).toBe('')
})

test('a server that starts is asked after until it is up', async () => {
  const { server, read, changed, load } = store()
  read.mockResolvedValue(status(4, 'nicole', 'starting'))
  server.status = status(4, 'nicole', 'starting')
  // twice, as Settings may open meanwhile: it is asked after once a second still
  await Promise.all([load(), load()])
  read.mockClear()
  await vi.advanceTimersByTimeAsync(3000)
  expect(read).toHaveBeenCalledTimes(3)
  expect(changed).not.toHaveBeenCalled()
  read.mockResolvedValue(status(4, 'nicole'))
  await vi.advanceTimersByTimeAsync(5000)
  expect(read).toHaveBeenCalledTimes(4)
  expect(changed).toHaveBeenCalledOnce()
  expect(server.status?.state).toBe('running')
})

test('a status read before a save doesn’t come back over it, and the start is followed on', async () => {
  const { server, read, send, load, save } = store()
  const before = asked<Status>()
  read.mockReturnValueOnce(before.promise)
  const reading = load()
  send.mockResolvedValueOnce(status(8, 'nicole', 'starting'))
  await save({ threads: 8 })
  before.answer(status(4, 'nicole'))
  await reading
  expect(server.status).toEqual(status(8, 'nicole', 'starting'))
  read.mockResolvedValue(status(8, 'nicole'))
  await vi.advanceTimersByTimeAsync(1000)
  expect(server.status?.state).toBe('running')
})

test('it is busy until a refused restart has been read again', async () => {
  const { server, read, busy, apply } = store()
  const again = asked<Status>()
  read.mockReturnValueOnce(again.promise)
  const restart = apply(async () => {
    throw new Error('No such command.')
  })
  await settle()
  expect(server.error).toBe('No such command.')
  expect(busy.mock.calls).toEqual([[true]])
  again.answer(status(4, 'nicole', 'failed'))
  await restart
  expect(server.status?.state).toBe('failed')
  expect(busy.mock.calls).toEqual([[true], [false]])
})
