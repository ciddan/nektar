// The sandbox where the model runs code, as Settings shows it (sandbox.rs on the server): Podman,
// the image, and the image's build, which "Running code" starts when it is on and the image isn't
// there.
import * as sandboxApi from './sandbox-api'
import type { SandboxStatus } from './server-types'
import { settings } from './settings.svelte'
import { errorMessage } from './util'

/** how often a build is asked after, in milliseconds */
const FOLLOW_EVERY = 1000

export const sandbox = $state({
  /** null until the server answers */
  status: null as SandboxStatus | null,
  /** why the server couldn't be asked, or the build not started */
  error: '',
})

let following: ReturnType<typeof setTimeout> | undefined

export async function loadSandbox() {
  try {
    sandbox.status = await sandboxApi.sandboxStatus()
    sandbox.error = ''
  } catch (e) {
    sandbox.error = errorMessage(e)
  }
  clearTimeout(following)
  if (sandbox.status?.building) following = setTimeout(loadSandbox, FOLLOW_EVERY)
}

/** Whether the model can run code: the setting is on, as it is by default, and Podman isn't
 * known to be missing. Asked before the server answers, the setting alone. */
export const codeOn = () => settings.advancedTools && sandbox.status?.podman !== false

/** Where the sandbox stands, in words; `ok` once it can run code. */
export function sandboxState(): { ok: boolean; text: string } {
  const status = sandbox.status
  if (!status) return { ok: false, text: sandbox.error || 'Asking the server…' }
  if (!status.podman) return { ok: false, text: 'Podman isn’t installed' }
  if (status.building) return { ok: false, text: 'Building the sandbox…' }
  if (status.failed) return { ok: false, text: 'The build failed' }
  if (!status.image) return { ok: false, text: 'Not built yet' }
  return { ok: true, text: 'The sandbox is ready' }
}

/** Builds the image, and follows the build. */
export async function buildSandbox() {
  try {
    sandbox.status = await sandboxApi.buildSandbox()
    sandbox.error = ''
  } catch (e) {
    sandbox.error = errorMessage(e)
  }
  await loadSandbox()
}

/** Turns "Running code" on or off; on, the image is built if it isn't there. */
export async function turnAdvancedTools(on: boolean) {
  settings.advancedTools = on
  if (on) await buildIfWanted()
}

/**
 * Builds the image when "Running code" is on and the image isn't there: as it is
 * turned on, and as Settings opens, since a new Nektar can want an image of a new tag. A build
 * that failed is built again only when asked.
 */
export async function buildIfWanted() {
  if (!settings.advancedTools) return
  if (!sandbox.status) await loadSandbox()
  const status = sandbox.status
  if (status?.podman && !status.image && !status.building && !status.failed) await buildSandbox()
}

/** Stops following a build, as Settings closes. */
export function stopFollowing() {
  clearTimeout(following)
}
