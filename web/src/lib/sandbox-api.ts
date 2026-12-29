// The sandbox where the model runs code: how it stands, and the build of its image.
import { getJson, postJson } from './http'
import type { SandboxStatus } from './server-types'

export const sandboxStatus = () => getJson<SandboxStatus>('/sandbox')

export const buildSandbox = () => postJson<SandboxStatus>('/sandbox/build', {})
