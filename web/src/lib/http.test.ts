import { afterEach, describe, expect, test, vi } from 'vitest'
import { RequestError, getJson, postJson, request } from './http'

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

afterEach(() => vi.unstubAllGlobals())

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
