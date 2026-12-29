// Follows a stream of the server's events to its end, through what breaks it: a turn's, a job's
// (turns-api.ts) and a download's (pulls.ts). A connection may drop, or go silent without a word,
// as when a phone sleeps or a laptop's lid is closed. The stream is then read again from the last
// event that had a number, at once when the page is shown again.
import { RequestError, serverEvents } from './http'

/** How long a stream may be quiet: the server says it's there every 15 s. */
export const QUIET_FOR = 25_000
/** How often the quiet is looked at. */
const LOOK_EVERY = 5000
/** The quiet after which a page shown again doesn't trust the connection it left. */
const TRUSTED_FOR = 5000

/** How long to wait before the stream is read again, once `tries` in a row brought nothing. */
const waitBefore = (tries: number) => Math.min(500 * 2 ** tries, 5000)

const pageShown = () => document.visibilityState === 'visible'

/** Waits before a stream is read again: longer after each try, until the page is shown again. */
function beforeRetry(tries: number, signal?: AbortSignal) {
  return new Promise<void>((resolve) => {
    const done = () => {
      clearTimeout(timer)
      document.removeEventListener('visibilitychange', shown)
      signal?.removeEventListener('abort', done)
      resolve()
    }
    const shown = () => {
      if (pageShown()) done()
    }
    const timer = setTimeout(done, waitBefore(tries))
    document.addEventListener('visibilitychange', shown)
    signal?.addEventListener('abort', done)
  })
}

/**
 * Reads the stream at `path`, and gives `event` each of its events in order, none twice if they
 * are numbered. `event` answers whether it was the last that is waited for: what the server sends
 * after it is read too, but once the stream drops then, it isn't read again. `signal` stops it.
 *
 * Settles once there is no more: "ended" when the last event came, "gone" when the server no
 * longer has the stream (it restarted), "stopped" by the signal.
 */
export async function followStream<E>(
  path: string,
  event: (event: E) => boolean,
  signal?: AbortSignal,
): Promise<'ended' | 'gone' | 'stopped'> {
  let ended = false
  let seen: number | undefined
  let heard = Date.now()
  let stream = new AbortController()
  const watch = setInterval(() => {
    if (Date.now() - heard > QUIET_FOR) stream.abort()
  }, LOOK_EVERY)
  const shown = () => {
    if (pageShown() && Date.now() - heard > TRUSTED_FOR) stream.abort()
  }
  const stop = () => stream.abort()
  document.addEventListener('visibilitychange', shown)
  signal?.addEventListener('abort', stop)
  try {
    for (let tries = 0; !signal?.aborted; tries++) {
      stream = new AbortController()
      heard = Date.now()
      try {
        const events = serverEvents<E>(path, stream.signal, seen, () => (heard = Date.now()))
        for await (const { id, event: next } of events) {
          if (signal?.aborted) return 'stopped'
          if (id) seen = id
          tries = 0
          if (event(next)) ended = true
        }
      } catch (e) {
        if (!ended && e instanceof RequestError && e.status === 404) return 'gone'
      }
      if (ended) return 'ended'
      if (!signal?.aborted) await beforeRetry(tries, signal)
    }
    return 'stopped'
  } finally {
    clearInterval(watch)
    document.removeEventListener('visibilitychange', shown)
    signal?.removeEventListener('abort', stop)
  }
}
