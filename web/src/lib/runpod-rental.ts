// What Settings says of a GPU rented from RunPod.
import type { RunPodDownload, RunPodPod, RunPodRental, Training } from './server-types'

/** Dollars, with their cents. */
export const dollars = (n: number): string =>
  n.toLocaleString('en-US', { style: 'currency', currency: 'USD' })

/** The pod RunPod may still have. */
export const livePod = (rental: RunPodRental): RunPodPod | undefined =>
  rental.pods.find((pod) => pod.state !== 'gone')

/** `12 of 26 GB, 240 MB/s` */
export function downloadText({ done_bytes, total_bytes, bytes_per_second }: RunPodDownload) {
  const gb = (bytes: number) => Math.round(bytes / 1e9)
  const speed =
    bytes_per_second === null
      ? ''
      : `, ${Math.round(bytes_per_second / 1e6).toLocaleString('en-US')} MB/s`
  return `${gb(done_bytes)} of ${gb(total_bytes)} GB${speed}`
}

/** What the rental is doing, in words. `trains`: a training runs on its pod. */
export function rentalText(rental: RunPodRental, trains = false): string {
  const pod = livePod(rental)
  if (!pod) return rental.open ? 'Looking for a free GPU' : 'Ended'
  // the first is nothing to remark on
  const nth = rental.pods.length > 1 ? `, pod ${rental.pods.length} of 3` : ''
  switch (pod.state) {
    case 'creating':
      return `Asking RunPod for a pod${nth}`
    case 'starting':
      return pod.download
        ? `Downloading the base model${nth}: ${downloadText(pod.download)}`
        : `Starting${nth}`
    case 'ready':
      return trains ? 'Training' : 'Ready to train'
    default:
      return 'Ending'
  }
}

/** A training that isn't over. */
export const isLive = ({ state }: Training): boolean =>
  state !== 'done' && state !== 'failed' && state !== 'stopped'

/** The trainings worth showing: those not over, in their turn, then the last few that are. */
export function shownTrainings(newestFirst: Training[], over = 3): Training[] {
  const live = newestFirst.filter(isLive).reverse()
  return [...live, ...newestFirst.filter((t) => !isLive(t)).slice(0, over)]
}

/** How far a training is, in words. */
export function trainingText(training: Training): string {
  const { state, step, steps, stopping, info, why } = training
  const n = (steps: number) => steps.toLocaleString('en-US')
  if (stopping) return 'Stopping'
  switch (state) {
    case 'waiting':
      return `Waiting for a pod · ${n(steps)} steps`
    case 'sending':
      return 'Being sent to the pod'
    case 'queued':
      return `Next on the pod · ${n(steps)} steps`
    case 'training':
      // before the first step, AI Toolkit's word for what it is doing says more
      return step || !info ? `Step ${n(step)} of ${n(steps)}` : info
    case 'done':
      return `Done · ${n(steps)} steps`
    case 'failed':
      return `Failed: ${why ?? 'for no known reason'}`
    default:
      return why ?? 'Stopped'
  }
}

/** What it has cost and may cost, and which pod does. */
export function costText(rental: RunPodRental): string {
  const pod = livePod(rental)
  const cost = `${dollars(rental.spent)} of at most ${dollars(rental.cap_usd)}`
  const of = pod ? [`${dollars(pod.price)} an hour`, pod.data_center, pod.name] : []
  return [cost, ...of].filter(Boolean).join(' · ')
}
