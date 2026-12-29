// What the stores of the servers Nektar runs have in common (flm-serve, llama-serve and
// kokoro-serve.svelte.ts): where the server stands, followed while it starts, and its settings,
// saved whole.
import type { ServeState } from './server-types'
import { errorMessage, latest } from './util'

/** How often a server that starts is asked after, in milliseconds. */
const FOLLOW_EVERY = 1000

interface Server<S> {
  /** null until Nektar answers, or when it doesn't */
  status: S | null
  /** why the last save or restart failed */
  error: string
}

interface How<S extends { settings: object }> {
  read: () => Promise<S>
  send: (settings: S['settings']) => Promise<S>
  /** a restart is under way, or a save of a server that is started again to apply it */
  busy: (on: boolean) => void
  /** a save starts the server again, or stops it: it is followed as a restart is */
  savesApply: boolean
  /** its status has been read */
  loaded?: () => void
  /** it may have started, or stopped: what the page has from it is old */
  changed?: () => void
}

/** Loads, saves and restarts `server`, the state of a store. */
export function serveStore<S extends { state?: ServeState; settings: object }>(
  server: Server<S>,
  { read, send, busy, savesApply, loaded, changed }: How<S>,
) {
  let checking = false
  let saving: Promise<void> = Promise.resolve()
  const answers = latest()

  /** Reads where the server stands. */
  async function load() {
    const newest = answers.next()
    const status = await read().catch(() => null)
    // (a change answered meanwhile knows better)
    if (newest()) server.status = status
    if (!server.status) return
    followStart()
    loaded?.()
  }

  /** While the server starts, asks after it, until it is up, or down. */
  function followStart() {
    if (checking || server.status?.state !== 'starting') return
    checking = true
    setTimeout(async () => {
      checking = false
      await load()
      if (server.status?.state !== 'starting') changed?.()
    }, FOLLOW_EVERY)
  }

  /** Shows what a change answers, or why it was refused; answers whether it went through. `seen`:
   * the error there was when the user made it, which it clears, and no newer one. */
  async function take(change: () => Promise<S>, seen: string): Promise<boolean> {
    try {
      const status = await change()
      answers.next()
      server.status = status
      if (server.error === seen) server.error = ''
      return true
    } catch (e) {
      server.error = errorMessage(e)
      return false
    }
  }

  /** Makes a change that starts the server again, and follows it. */
  async function apply(change: () => Promise<S>, seen = server.error) {
    busy(true)
    if (!(await take(change, seen))) await load()
    busy(false)
    changed?.()
    followStart()
  }

  /** Saves a change to the settings, which are sent whole: after the save before it, so that it
   * is made to what that one left. */
  function save(change: Partial<S['settings']>): Promise<void> {
    const seen = server.error
    saving = saving.then(async () => {
      const status = server.status
      if (!status) return
      const sent = () => send({ ...status.settings, ...change })
      if (savesApply) await apply(sent, seen)
      else await take(sent, seen)
    })
    return saving
  }

  return { load, save, apply }
}
