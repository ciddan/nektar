// Every request the page makes to its server goes through `request`: with the page's header, and
// a refusal thrown as an error that carries its status. Server-sent events too, which is why the
// page reads them with `fetch` and not `EventSource`, which can't send a header.

/** The header that says a request is the page's own. The server's page-only routes require it. */
const PAGE = { 'X-Nektar-UI': '1' }

/** A request the server refused: what it said, and the HTTP status. */
export class RequestError extends Error {
  constructor(
    message: string,
    readonly status: number,
  ) {
    super(message)
  }
}

/** What a refusal says: the server's `error`, in either of its two shapes, or the status. */
async function errorText(r: Response): Promise<string> {
  try {
    const b = (await r.json()) as { error?: { message?: string } | string }
    if (typeof b.error === 'string') return b.error
    return b.error?.message || `${r.status} ${r.statusText}`
  } catch {
    return `${r.status} ${r.statusText}`
  }
}

/** Asks the server; throws a `RequestError` unless it answers 2xx. */
export async function request(path: string, init?: RequestInit): Promise<Response> {
  const response = await fetch(path, { ...init, headers: { ...PAGE, ...init?.headers } })
  if (!response.ok) throw new RequestError(await errorText(response), response.status)
  return response
}

/** The JSON at a path. */
export const getJson = async <T>(path: string, signal?: AbortSignal): Promise<T> =>
  (await request(path, { signal })).json()

/** What the server answers to JSON sent to a path. With `keepalive`, for a small body, the browser
 * finishes sending it though the page is closed. */
export const sendJson = async <T>(
  path: string,
  method: 'POST' | 'PUT',
  body: unknown,
  { keepalive = false } = {},
): Promise<T> =>
  (
    await request(path, {
      method,
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
      keepalive,
    })
  ).json()

export const postJson = <T>(path: string, body: unknown) => sendJson<T>(path, 'POST', body)

/** What the server answers to a file sent to a path, as it is: `type` says what it is. */
export const postFile = async <T>(path: string, file: Blob, type: string): Promise<T> =>
  (await request(path, { method: 'POST', headers: { 'Content-Type': type }, body: file })).json()

/** Server-sent events from a path, each with its number (0: not numbered), until the stream
 * ends or drops. `seen`: the number of the last one read before, for the server to go on after.
 * `heard` is told of whatever comes, a comment that only keeps the stream open too. */
export async function* serverEvents<E>(
  path: string,
  signal: AbortSignal,
  seen?: number,
  heard?: () => void,
): AsyncGenerator<{ id: number; event: E }> {
  const headers: Record<string, string> =
    seen === undefined ? {} : { 'Last-Event-ID': String(seen) }
  const response = await request(path, { headers, signal })
  if (!response.body) return
  const reader = response.body.getReader()
  const decoder = new TextDecoder()
  let buffer = ''
  try {
    for (;;) {
      const { value, done } = await reader.read()
      heard?.()
      buffer += decoder.decode(value ?? new Uint8Array(), { stream: !done })
      const frames = buffer.split(/\r?\n\r?\n/)
      buffer = frames.pop() ?? ''
      for (const frame of frames) {
        let id = 0
        let data = ''
        for (const line of frame.split(/\r?\n/)) {
          if (line.startsWith('id:')) id = Number(line.slice(3).trim())
          else if (line.startsWith('data:')) data += line.slice(line.startsWith('data: ') ? 6 : 5)
        }
        // a comment that only keeps the stream open has neither
        if (!data) continue
        yield { id, event: JSON.parse(data) as E }
      }
      if (done) return
    }
  } finally {
    reader.cancel().catch(() => {})
  }
}
