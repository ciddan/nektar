// A server's event streams for the unit tests: each is written, broken and refused by the test.
import { vi } from 'vitest'

/** A stream the page reads. */
export interface OpenStream {
  path: string
  /** the number of the last event the page says it has; none sent: null */
  after: string | null
  /** the page let go of it */
  aborted: boolean
  /** sends an event, with its number unless it has none */
  send: (event: unknown, id?: number) => void
  /** says the stream is still there, without an event */
  comment: () => void
  /** ends the stream, as the server does after the last event */
  close: () => void
  /** the connection drops */
  drop: () => void
}

/**
 * Stands in for the server and for the page's document. `streams` has every stream asked for, in
 * order; with `gone` set, the server knows of none, and `away`, can't be reached.
 */
export function eventServer() {
  const server = {
    streams: [] as OpenStream[],
    gone: false,
    away: false,
    /** the page is shown again, or hidden */
    show(visible: boolean) {
      page.visibilityState = visible ? 'visible' : 'hidden'
      page.dispatchEvent(new Event('visibilitychange'))
    },
    /** the newest stream */
    get last(): OpenStream {
      const last = server.streams.at(-1)
      if (!last) throw new Error('No stream was asked for')
      return last
    },
  }
  const page = Object.assign(new EventTarget(), { visibilityState: 'visible' })
  vi.stubGlobal('document', page)
  vi.stubGlobal(
    'fetch',
    vi.fn(async (path: string, init?: RequestInit) => {
      if (server.away) throw new TypeError('Failed to fetch')
      if (server.gone) return new Response('{"error":"No such stream."}', { status: 404 })
      const bytes = new TextEncoder()
      let to: ReadableStreamDefaultController<Uint8Array>
      const body = new ReadableStream<Uint8Array>({ start: (controller) => void (to = controller) })
      const write = (text: string) => to.enqueue(bytes.encode(text))
      const stream: OpenStream = {
        path,
        after: new Headers(init?.headers).get('Last-Event-ID'),
        aborted: false,
        send: (event, id) => write(`${id ? `id: ${id}\n` : ''}data: ${JSON.stringify(event)}\n\n`),
        comment: () => write(': still here\n\n'),
        close: () => to.close(),
        drop: () => to.error(new TypeError('network error')),
      }
      init?.signal?.addEventListener('abort', () => {
        stream.aborted = true
        to.error(new DOMException('aborted', 'AbortError'))
      })
      server.streams.push(stream)
      return new Response(body)
    }),
  )
  return server
}
