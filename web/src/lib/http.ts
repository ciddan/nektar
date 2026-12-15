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
export const getJson = async <T>(path: string): Promise<T> => (await request(path)).json()

/** What the server answers to JSON sent to a path. */
export const postJson = async <T>(path: string, body: unknown): Promise<T> =>
  (
    await request(path, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    })
  ).json()

/** Server-sent events from a path, each with its number (0: not numbered), until the stream
 * ends or drops. `seen`: the number of the last one read before, for the server to go on after. */
export async function* serverEvents<E>(
  path: string,
  signal: AbortSignal,
  seen?: number,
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

/** What to do with a stream `followEvents` reads. */
export interface Follower<E> {
  /** each event, as it comes */
  event(event: E): void
  /** the stream ended, dropped, or wasn't let open: the stream is read again after this, in a
   * moment, unless it aborts the signal */
  dropped(): Promise<void>
}

/** How long `followEvents` waits to read a stream again, as `EventSource` does. */
export const RETRY_MS = 3000

/** Follows a stream of server-sent events as `EventSource` does, but with the page's header:
 * reads it again when it drops, until `signal` aborts. */
export async function followEvents<E>(
  path: string,
  signal: AbortSignal,
  follower: Follower<E>,
): Promise<void> {
  while (!signal.aborted) {
    try {
      for await (const { event } of serverEvents<E>(path, signal)) {
        if (signal.aborted) return
        follower.event(event)
      }
    } catch {
      // the stream dropped, or the server refused it: the follower asks what became of it
    }
    if (signal.aborted) return
    await follower.dropped()
    if (signal.aborted) return
    await new Promise<void>((resume) => {
      const timer = setTimeout(resume, RETRY_MS)
      signal.addEventListener(
        'abort',
        () => {
          clearTimeout(timer)
          resume()
        },
        { once: true },
      )
    })
  }
}
