// flm serve as the desktop app runs it: the settings it starts with, and whether it runs.
import * as api from './api'
import { refresh } from './engine.svelte'

export const flmServe = $state({
  /** null until the server answers, or when it doesn't */
  status: null as api.ServeStatus | null,
  /** a start or restart is under way */
  restarting: false,
  /** why the last save or restart failed */
  error: '',
})

let checking: ReturnType<typeof setTimeout> | null = null

export async function loadServe() {
  try {
    flmServe.status = await api.serveStatus()
  } catch {
    flmServe.status = null
    return
  }
  followStart()
}

/** While flm serve starts, checks on it every second; once it's up (or down), checks the
 * engine, so the page needn't wait for its next check to see it. */
function followStart() {
  if (checking || flmServe.status?.state !== 'starting') return
  checking = setTimeout(async () => {
    checking = null
    await loadServe()
    if (flmServe.status?.state !== 'starting') void refresh(true)
  }, 1000)
}

/** Saves a change to the settings. It applies the next time Nektar starts flm serve. */
export async function saveServe(change: Partial<api.ServeSettings>) {
  if (!flmServe.status) return
  try {
    flmServe.status = await api.saveServeSettings({ ...flmServe.status.settings, ...change })
    flmServe.error = ''
  } catch (e) {
    flmServe.error = e instanceof Error ? e.message : String(e)
  }
}

/** Starts flm serve with the saved settings, stopping the one Nektar started first. */
export async function restartServe() {
  flmServe.restarting = true
  try {
    flmServe.status = await api.restartServe()
    flmServe.error = ''
  } catch (e) {
    flmServe.error = e instanceof Error ? e.message : String(e)
    await loadServe()
  } finally {
    flmServe.restarting = false
  }
  // the engine is gone while it restarts
  void refresh(true)
  followStart()
}
