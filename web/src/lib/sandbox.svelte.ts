// The sandbox where the model runs code, as Settings shows it (sandbox.rs on the server): Podman,
// the image, and the image's build, which "Advanced tool calling" starts the first time it is
// turned on.
import * as api from './api'
import { settings } from './settings.svelte'

/** how often a build is asked after, in milliseconds */
const FOLLOW_EVERY = 1000

export const sandbox = $state({
  /** null until the server answers */
  status: null as api.SandboxStatus | null,
  /** why the server couldn't be asked, or the build not started */
  error: '',
})

let following: ReturnType<typeof setTimeout> | undefined

export async function loadSandbox() {
  try {
    sandbox.status = await api.sandboxStatus()
    sandbox.error = ''
  } catch (e) {
    sandbox.error = e instanceof Error ? e.message : String(e)
  }
  clearTimeout(following)
  if (sandbox.status?.building) following = setTimeout(loadSandbox, FOLLOW_EVERY)
}

/** Builds the image, and follows the build. */
export async function buildSandbox() {
  try {
    sandbox.status = await api.buildSandbox()
    sandbox.error = ''
  } catch (e) {
    sandbox.error = e instanceof Error ? e.message : String(e)
  }
  await loadSandbox()
}

/** Turns "Advanced tool calling" on or off; on, the image is built if it isn't there. */
export async function turnAdvancedTools(on: boolean) {
  settings.advancedTools = on
  if (!on) return
  if (!sandbox.status) await loadSandbox()
  const status = sandbox.status
  if (status?.podman && !status.image && !status.building) await buildSandbox()
}

/** Stops following a build, as Settings closes. */
export function stopFollowing() {
  clearTimeout(following)
}
