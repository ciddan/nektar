// Queue writes to the same entry in order. A failure keeps its unsaved work for the next edit
// or an explicit retry. Other entries can still save.
import { SvelteMap } from 'svelte/reactivity'
import { errorMessage } from './util'

interface Work {
  label: string
  run(): Promise<void>
  /** called when a newer change replaces the work before it runs */
  dropped?(): void
}

interface Queue {
  work: Work[]
  revision: number
  /** how many are saving it now: more than one only once the page was left */
  running: number
  timer?: ReturnType<typeof setTimeout>
}

const queues = new Map<string, Queue>()
export const saveErrors = new SvelteMap<string, string>()

export function queueWrite(key: string, work: Work, { delay = 0, replace = false } = {}) {
  const queue = queues.get(key) ?? { work: [], revision: 0, running: 0 }
  queues.set(key, queue)
  if (replace) {
    for (const old of queue.work.splice(0)) old.dropped?.()
    queue.revision++
  }
  queue.work.push(work)
  clearTimeout(queue.timer)
  queue.timer = undefined
  if (delay) {
    queue.timer = setTimeout(() => {
      queue.timer = undefined
      void flush(key, queue)
    }, delay)
  } else {
    void flush(key, queue)
  }
  for (const [other, pending] of queues) {
    if (other !== key && saveErrors.has(other)) void flush(other, pending)
  }
}

async function flush(key: string, queue: Queue) {
  if (queue.running || queue.timer) return
  queue.running++
  let failed = false
  while (queue.work.length && !queue.timer) {
    const work = queue.work.shift()!
    const revision = queue.revision
    try {
      await work.run()
      saveErrors.delete(key)
    } catch (error) {
      // A newer change can replace the failed work, for example deleting the chat.
      if (revision !== queue.revision) continue
      queue.work.unshift(work)
      saveErrors.set(key, failure(work, error))
      failed = true
      break
    }
  }
  finish(key, queue, failed)
}

const failure = (work: Work, error: unknown) =>
  `Couldn’t save ${work.label}. ${errorMessage(error)}`

/** One of those saving `queue` is done: the last goes on with what was queued meanwhile. */
function finish(key: string, queue: Queue, failed: boolean) {
  queue.running--
  if (queue.running) return
  if (!queue.work.length) queues.delete(key)
  else if (!failed) void flush(key, queue)
}

/** Sends all the work of `queue` at once. What fails is queued again, unless it was replaced. */
async function sendAll(key: string, queue: Queue) {
  const work = queue.work.splice(0)
  if (!work.length) return
  const revision = queue.revision
  queue.running++
  const done = await Promise.allSettled(work.map((one) => one.run()))
  const failed = work.filter((_, i) => done[i]!.status === 'rejected')
  const again = failed.length > 0 && revision === queue.revision
  if (again) {
    const first = done.find((one) => one.status === 'rejected')
    queue.work.unshift(...failed)
    saveErrors.set(key, failure(failed[0]!, first?.reason))
  } else if (!failed.length) {
    saveErrors.delete(key)
  }
  finish(key, queue, again)
}

/** Whether a write for `key` waits or is being sent: one that failed waits until it is saved. */
export const hasWrites = (key: string) => queues.has(key)

/** Settles once the writes queued for `key` so far are done, or replaced by a newer change. */
export function afterWrites(key: string): Promise<void> {
  return new Promise((resolve) => {
    queueWrite(key, { label: 'the earlier changes', run: async () => resolve(), dropped: resolve })
  })
}

/** Settles once every write queued so far is done: those of each entry, at once. */
export const afterAllWrites = () => Promise.all([...queues.keys()].map(afterWrites)).then(() => {})

export function flushWrites() {
  for (const [key, queue] of queues) {
    clearTimeout(queue.timer)
    queue.timer = undefined
    void flush(key, queue)
  }
}

const leaving: (() => void)[] = []

/** Has `send` called too as the page is left: for what waits to be sent and isn't queued here. */
export const onLeaving = (send: () => void) => void leaving.push(send)

/** Sends every write queued, as the page is left: closed or reloaded, it isn't there to send one
 * after another, so they go at once, beside any being saved. The browser finishes those sent. */
export function sendWritesLeaving() {
  for (const send of leaving) send()
  for (const [key, queue] of queues) {
    clearTimeout(queue.timer)
    queue.timer = undefined
    void sendAll(key, queue)
  }
}
