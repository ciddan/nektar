// A server for the unit tests: its event streams, each written, broken and refused by the test, and
// what it answers to anything else.
import { vi } from 'vitest'

/** A stream the page reads. */
interface OpenStream {
  path: string
  /** the number of the last event the page says it has; none sent: null */
  after: string | null
  /** the page let go of it */
  aborted: boolean
  /** sends an event, with its number unless it has none */
  send: (event: unknown, id?: number) => void
  /** says the stream is still there, without an event */
  comment: () => void
  /** ends the stream, as the server does after the last event, if it hasn't ended */
  close: () => void
  /** the connection drops */
  drop: () => void
}

const isStream = (path: string) => /\/events$|\/pull\?/.test(path)

/** Answers a request with JSON, from what it was sent; or with a refusal. */
type Answer = (body: unknown) => unknown

/** A refusal of the server's: `Answer`s answer it, or throw it. */
export const refusal = (status: number, error: string) =>
  new Response(JSON.stringify({ error }), { status })

/**
 * Stands in for the server and for the page's document. `streams` has every stream asked for, in
 * order; with `gone` set, the server knows of none, and `away`, can't be reached. `answers` has
 * what isn't a stream, by method and path: "POST /turns"; what isn't there is answered null.
 */
export function eventServer() {
  const server = {
    streams: [] as OpenStream[],
    answers: {} as Record<string, Answer>,
    gone: false,
    /** the conversation the server is writing a reply in: it takes no message into it meanwhile,
     * nor which branch it shows */
    answering: '',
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
      const saves = /^\/store\/conversations\/([^/]+)(\/messages\/)?/.exec(path)
      if (init?.method === 'PUT' && saves?.[1] === server.answering) {
        if (saves[2] || 'leaf' in JSON.parse(init.body as string))
          return refusal(409, 'Nektar is answering in this conversation.')
      }
      const answer = server.answers[`${init?.method ?? 'GET'} ${path.split('?')[0]}`]
      if (answer) {
        const sent = typeof init?.body === 'string' ? JSON.parse(init.body) : undefined
        const given = init?.signal
        const letGo = new Promise<never>((_, reject) => {
          given?.addEventListener('abort', () => reject(given.reason))
        })
        const said = await Promise.race([answer(sent), letGo])
        return said instanceof Response ? said : new Response(JSON.stringify(said ?? null))
      }
      if (!isStream(path)) return new Response('null')
      if (server.gone) return new Response('{"error":"No such stream."}', { status: 404 })
      const bytes = new TextEncoder()
      let to: ReadableStreamDefaultController<Uint8Array>
      const body = new ReadableStream<Uint8Array>({ start: (controller) => void (to = controller) })
      let over = false
      const write = (text: string) => to.enqueue(bytes.encode(text))
      const stream: OpenStream = {
        path,
        after: new Headers(init?.headers).get('Last-Event-ID'),
        aborted: false,
        send: (event, id) => write(`${id ? `id: ${id}\n` : ''}data: ${JSON.stringify(event)}\n\n`),
        comment: () => write(': still here\n\n'),
        close: () => {
          if (!over) to.close()
          over = true
        },
        drop: () => {
          over = true
          to.error(new TypeError('network error'))
        },
      }
      init?.signal?.addEventListener('abort', () => {
        stream.aborted = true
        over = true
        to.error(new DOMException('aborted', 'AbortError'))
      })
      server.streams.push(stream)
      return new Response(body)
    }),
  )
  return server
}
