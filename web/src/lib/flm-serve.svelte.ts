// flm serve as the desktop app runs it: the settings it starts with, and whether it runs.
import * as serversApi from './servers-api'
import type { ServeStatus } from './server-types'
import { refresh } from './engine.svelte'
import { serveStore } from './serve-store'

export const flmServe = $state({
  /** null until the server answers, or when it doesn't */
  status: null as ServeStatus | null,
  /** a start or restart is under way */
  restarting: false,
  /** why the last save or restart failed */
  error: '',
})

const server = serveStore<ServeStatus>(flmServe, {
  read: serversApi.serveStatus,
  send: serversApi.saveServeSettings,
  busy: (on) => (flmServe.restarting = on),
  savesApply: false,
  // the page needn't wait for its next check of the engine to see it
  changed: () => void refresh(true),
})

export const loadServe = server.load

/** Saves a change to the settings. It applies the next time Nektar starts flm serve. */
export const saveServe = server.save

/** Starts flm serve with the saved settings, stopping the one Nektar started first. */
export const restartServe = () => server.apply(serversApi.restartServe)
