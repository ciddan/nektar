// What the stores of the servers Nektar runs have in common (flm-serve, llama-serve and
// kokoro-serve.svelte.ts): where the server stands, followed while it starts, and its settings,
// saved whole.
import type { ServeState } from './server-types'
import { onLeaving } from './store-writes.svelte'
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

/** A change to the settings the user made, and how many had failed by then: once it is saved it
 * clears the error of those, and no newer one. */
interface Change<S> {
  change: Partial<S>
  seen: number
}

/** Loads, saves and restarts `server`, the state of a store. */
export function serveStore<S extends { state?: ServeState; settings: object }>(
  server: Server<S>,
  { read, send, busy, savesApply, loaded, changed }: How<S>,
) {
  let checking = false
  let saving: Promise<void> = Promise.resolve()
  /** what waits for the save before it, in the order it was made */
  let waiting: Change<S['settings']>[] = []
  /** what was sent, and isn't in the status yet */
  let onItsWay: Partial<S['settings']> = {}
  const answers = latest()
  /** how many changes have failed: the error is the last one's */
  let failures = 0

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
   * how many had failed when the user made it. */
  async function take(change: () => Promise<S>, seen: number): Promise<boolean> {
    try {
      const status = await change()
      answers.next()
      server.status = status
      if (failures === seen) server.error = ''
      return true
    } catch (e) {
      failures++
      server.error = errorMessage(e)
      return false
    }
  }

  /** Makes a change that starts the server again, and follows it. */
  async function apply(change: () => Promise<S>, seen = failures) {
    busy(true)
    if (!(await take(change, seen))) await load()
    busy(false)
    changed?.()
    followStart()
  }

  /** Sends a change to the settings, which are sent whole, and shows what comes of it. */
  async function sendChange({ change, seen }: Change<S['settings']>) {
    const sent = async () => {
      // (there is none when the change before it failed, and Nektar didn't answer after that)
      const { settings } = server.status ?? (await read())
      onItsWay = { ...onItsWay, ...change }
      return send({ ...settings, ...onItsWay })
    }
    if (savesApply) await apply(sent, seen)
    else await take(sent, seen)
    onItsWay = {}
  }

  /** Saves a change to the settings: after the save before it, so that it is made to what that one
   * left. One that still waits, and that this one overwrites, isn't sent. */
  function save(change: Partial<S['settings']>): Promise<void> {
    waiting = waiting.filter((old) => Object.keys(old.change).some((key) => !(key in change)))
    waiting.push({ change, seen: failures })
    saving = saving.then(async () => {
      const next = waiting.shift()
      if (next) await sendChange(next)
    })
    return saving
  }

  // A save may wait for minutes, as llama-server is started again only once no reply is in flight.
  // The page is left: what waits goes at once, as one, with what is on its way, which the server
  // has already.
  onLeaving(() => {
    const last = waiting.at(-1)
    if (!last) return
    const all = waiting.reduce((sum, { change }) => ({ ...sum, ...change }), {})
    waiting = []
    void sendChange({ change: all, seen: last.seen })
  })

  return { load, save, apply }
}
