import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { serveStore } from './serve-store'
import type { ServeState } from './server-types'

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

test('a save after one that was refused doesn’t hide why, until the user makes another', async () => {
  const { server, send, save } = store()
  send.mockRejectedValueOnce(new Error('Too many threads.'))
  await Promise.all([save({ threads: 99 }), save({ voice: 'emma' })])
  expect(server.status?.settings).toEqual({ threads: 4, voice: 'emma' })
  expect(server.error).toBe('Too many threads.')
  await save({ threads: 8 })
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
