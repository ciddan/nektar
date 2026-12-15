import { afterEach, describe, expect, test, vi } from 'vitest'
import {
  RETRY_MS,
  RequestError,
  followEvents,
  getJson,
  postJson,
  request,
  serverEvents,
} from './http'

/** What the page asked for last: `fetch` answers `response` and keeps the request. */
function answering(response: Response) {
  const fetched = vi.fn<typeof fetch>(async () => response)
  vi.stubGlobal('fetch', fetched)
  return () => {
    const [path, init] = fetched.mock.calls.at(-1)!
    return { path, init, headers: init?.headers as Record<string, string> }
  }
}

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, statusText: 'Status text' })

afterEach(() => {
  vi.unstubAllGlobals()
  vi.useRealTimers()
})

describe('request', () => {
  test('says the request is the page’s own', async () => {
    const asked = answering(json({}))
    await request('/health')
    expect(asked().headers).toEqual({ 'X-Nektar-UI': '1' })
  })

  test('keeps the caller’s headers beside the page’s', async () => {
    const asked = answering(json({}))
    await request('/turns/t1/events', { headers: { 'Last-Event-ID': '7' } })
    expect(asked().headers).toEqual({ 'X-Nektar-UI': '1', 'Last-Event-ID': '7' })
  })

  test('throws a refusal with its status and what the server said', async () => {
    answering(json({ error: { message: 'No such turn.' } }, 404))
    const refused = await request('/turns/t1/events').catch((e: unknown) => e)
    expect(refused).toBeInstanceOf(RequestError)
    expect(refused).toMatchObject({ status: 404, message: 'No such turn.' })
  })

  test('reads an error that is plain text too', async () => {
    answering(json({ error: 'The model is busy.' }, 409))
    await expect(request('/v1/models')).rejects.toMatchObject({
      status: 409,
      message: 'The model is busy.',
    })
  })

  test('says the status when the refusal has no words', async () => {
    answering(new Response('<html>', { status: 502, statusText: 'Bad Gateway' }))
    await expect(request('/health')).rejects.toMatchObject({
      status: 502,
      message: '502 Bad Gateway',
    })
  })
})

test('getJson answers what the server sent', async () => {
  answering(json({ status: 'ok' }))
  expect(await getJson('/health')).toEqual({ status: 'ok' })
})

test('postJson sends its body as JSON, with the page’s header', async () => {
  const asked = answering(json({ turn: 't1' }))
  expect(await postJson('/turns', { kind: 'compact' })).toEqual({ turn: 't1' })
  const { path, init, headers } = asked()
  expect(path).toBe('/turns')
  expect(init).toMatchObject({ method: 'POST', body: '{"kind":"compact"}' })
  expect(headers).toEqual({ 'X-Nektar-UI': '1', 'Content-Type': 'application/json' })
})

/** A stream of server-sent events, as the server writes it. */
const stream = (text: string) =>
  new Response(text, { headers: { 'Content-Type': 'text/event-stream' } })

describe('serverEvents', () => {
  test('reads each event, with its number, and passes over a comment', async () => {
    const asked = answering(stream('id: 1\ndata: {"a":1}\n\n: keepalive\n\ndata: {"a":2}\r\n\r\n'))
    const read = []
    for await (const e of serverEvents('/turns/t1/events', new AbortController().signal, 0))
      read.push(e)
    expect(read).toEqual([
      { id: 1, event: { a: 1 } },
      { id: 0, event: { a: 2 } },
    ])
    expect(asked().headers).toEqual({ 'X-Nektar-UI': '1', 'Last-Event-ID': '0' })
  })

  test('sends no Last-Event-ID when nothing was read before', async () => {
    const asked = answering(stream(''))
    for await (const _ of serverEvents('/flm/pull?id=p', new AbortController().signal));
    expect(asked().headers).toEqual({ 'X-Nektar-UI': '1' })
  })
})

describe('followEvents', () => {
  test('reads the stream again a moment after it drops, until the signal aborts', async () => {
    vi.useFakeTimers()
    const replies = [stream('data: 1\n\n'), stream('data: 2\n\n')]
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => replies.shift() ?? stream('')),
    )
    const controller = new AbortController()
    const events: number[] = []
    let drops = 0
    const following = followEvents<number>('/llama/pull?id=p', controller.signal, {
      event(n) {
        events.push(n)
        if (n === 2) controller.abort()
      },
      async dropped() {
        drops++
      },
    })
    await vi.advanceTimersByTimeAsync(0)
    expect(events).toEqual([1])
    expect(drops).toBe(1)
    await vi.advanceTimersByTimeAsync(RETRY_MS)
    await following
    expect(events).toEqual([1, 2])
    // stopped by the follower: not a drop
    expect(drops).toBe(1)
  })

  test('asks the follower when the server refuses the stream', async () => {
    answering(json({ error: 'No such download.' }, 404))
    const controller = new AbortController()
    await followEvents('/flm/pull?id=gone', controller.signal, {
      event() {},
      async dropped() {
        controller.abort()
      },
    })
    expect(controller.signal.aborted).toBe(true)
  })
})
