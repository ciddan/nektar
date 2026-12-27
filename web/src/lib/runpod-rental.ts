// What the page says of a GPU rented from RunPod, and of the trainings on it.
import type {
  RunPodDownload,
  RunPodPod,
  RunPodRental,
  RunPodStock,
  Training,
  TrainingPace,
} from './server-types'

/** Dollars, with their cents. */
export const dollars = (n: number): string =>
  n.toLocaleString('en-US', { style: 'currency', currency: 'USD' })

/** How many of a GPU RunPod has free. */
export const STOCK: Record<RunPodStock, string> = {
  high: 'many free',
  medium: 'some free',
  low: 'few free',
  none: 'none free now',
  unknown: '',
}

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
    case 'asked':
      return `Waits for your approval · ${n(steps)} steps`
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

const HOUR = 3_600_000
/** what the server keeps of a pod's time to end it in (runpod/watch.rs) */
const WRAP_UP = 5 * 60_000

/** A time, roughly: `40 minutes`, `3.5 hours`. */
export function timeText(ms: number): string {
  const minutes = Math.max(1, Math.round(ms / 60_000))
  if (minutes < 100) return minutes === 1 ? 'a minute' : `${minutes} minutes`
  return `${(ms / HOUR).toFixed(1)} hours`
}

/** How long a pod runs before it has cost `cap` dollars. */
export const longest = (cap: number, price: number): string => timeText((cap / price) * HOUR)

/** The steps still to train, of the trainings that aren't over. */
export const stepsLeft = (trainings: Training[]): number =>
  trainings.filter(isLive).reduce((sum, t) => sum + Math.max(0, t.steps - t.step), 0)

export interface Estimate {
  ms: number
  cost: number
}

/** What so many steps take on a pod with this GPU, from asking for it to its end, as trainings
 * before did; none when none has run on it. */
export function estimate(
  steps: number,
  price: number,
  pace: TrainingPace | undefined,
): Estimate | undefined {
  if (!pace?.step_ms) return undefined
  const ms = (pace.start_ms ?? 0) + steps * pace.step_ms + WRAP_UP
  return { ms, cost: (ms / HOUR) * price }
}

/** A cap that leaves room above what is likely: half as much again, in whole fives. */
export const roomyCap = (cost: number): number => Math.min(1000, Math.ceil((cost * 1.5) / 5) * 5)
