// RunPod, which rents GPUs: its settings, the account, and the pod there is.
import { getJson, postJson } from './http'
import type { RunPodAccount, RunPodRental, RunPodSettings, RunPodStatus } from './server-types'

export const runpodStatus = () => getJson<RunPodStatus>('/runpod')

/** What RunPod says of the account, asked of it now. */
export const runpodAccount = () => getJson<RunPodAccount>('/runpod/account')

/** Saves the settings; `key` left out keeps the saved key, null or '' takes it away. */
export const saveRunPodSettings = (settings: RunPodSettings & { key?: string | null }) =>
  postJson<RunPodStatus>('/runpod/settings', settings)

/** The GPU rented now, or the last one; null when none ever was. */
export const runpodRental = () => getJson<RunPodRental | null>('/runpod/pods')

/** Ends a rental, and its pod once what was trained on it is here, or without it. */
export const endRunPodRental = (id: string, without_files: boolean) =>
  postJson<RunPodRental | null>(`/runpod/pods/${encodeURIComponent(id)}/end`, { without_files })

/** Has a stopped pod started again for what is on it; `cap_usd`: what it may cost in all. */
export const fetchFromRunPod = (id: string, cap_usd?: number) =>
  postJson<RunPodRental | null>(`/runpod/pods/${encodeURIComponent(id)}/fetch`, { cap_usd })

/** Lets the pod cost more. */
export const raiseRunPodCap = (id: string, cap_usd: number) =>
  postJson<RunPodRental | null>(`/runpod/pods/${encodeURIComponent(id)}/cap`, { cap_usd })
