// What the Monitor shows, polled once a second while it is open.
import * as modelsApi from '../models-api'
import * as monitorApi from '../monitor-api'
import type { Health } from '../server-types'
import { chat } from '../turn-state.svelte'
import { clock } from '../turn-clock.svelte'
import { profileTurn, type ProfiledTurn } from './phases'
import { errorMessage } from '../util'

/** samples kept for the live speed chart: one a second, two minutes */
export const LIVE_SAMPLES = 120

export const monitor = $state({
  health: null as Health | null,
  turns: [] as ProfiledTurn[],
  error: '',
  /** tokens written per second, one sample a second, oldest first */
  liveTps: [] as number[],
})

let lastTokens = 0
let lastAt = 0

/** Tokens per second since the last sample, from this page's own streaming reply. The runners report
 * no live state, so a reply from another client does not show here. */
function sampleSpeed(): number {
  const now = performance.now()
  const writing = chat.busy && clock.firstToken > 0
  const tokens = writing ? clock.tokens : 0
  const rate =
    writing && lastAt && tokens >= lastTokens ? ((tokens - lastTokens) * 1000) / (now - lastAt) : 0
  lastTokens = tokens
  lastAt = now
  return rate
}

async function poll() {
  monitor.liveTps.push(sampleSpeed())
  if (monitor.liveTps.length > LIVE_SAMPLES) monitor.liveTps.shift()
  try {
    const [h, turns] = await Promise.all([modelsApi.health(), monitorApi.profile()])
    monitor.health = h
    monitor.turns = turns.map(profileTurn)
    monitor.error = ''
  } catch (e) {
    monitor.error = errorMessage(e)
  }
}

/** Starts polling; returns the function that stops it. */
export function watch(): () => void {
  poll()
  const timer = setInterval(poll, 1000)
  return () => clearInterval(timer)
}
