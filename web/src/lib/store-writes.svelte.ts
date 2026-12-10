// Queue writes to the same entry in order. A failure keeps its unsaved work for the next edit
// or an explicit retry. Other entries can still save.
import { SvelteMap } from 'svelte/reactivity'

interface Work {
  label: string
  run(): Promise<void>
  /** called when a newer change replaces the work before it runs */
  dropped?(): void
}

interface Queue {
  work: Work[]
  revision: number
  running: boolean
  timer?: ReturnType<typeof setTimeout>
}

const queues = new Map<string, Queue>()
export const saveErrors = new SvelteMap<string, string>()

export function queueWrite(key: string, work: Work, { delay = 0, replace = false } = {}) {
  const queue = queues.get(key) ?? { work: [], revision: 0, running: false }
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
  queue.running = true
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
      saveErrors.set(
        key,
        `Couldn’t save ${work.label}. ${String(error instanceof Error ? error.message : error)}`,
      )
      break
    }
  }
  queue.running = false
  if (!queue.work.length) queues.delete(key)
}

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
