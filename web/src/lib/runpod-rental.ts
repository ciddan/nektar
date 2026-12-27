// What the page says of a GPU rented from RunPod, and of the trainings on it.
import type {
  RunPodDownload,
  RunPodFetching,
  RunPodPod,
  RunPodRental,
  RunPodStock,
  Training,
  TrainingPace,
} from './server-types'
import { byteSize } from './util'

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

/** `Fetching mira: 120 MB of 218 MB` */
export const fetchingText = ({ training, done_bytes, total_bytes }: RunPodFetching): string =>
  `Fetching ${training}: ${byteSize(done_bytes)} of ${byteSize(total_bytes)}`

/** What a stopped pod may cost in all when it is started again for the files on it: an hour more,
 * when what is left of its cap doesn't pay for much; none when it does. */
export function capToFetch(rental: RunPodRental): number | undefined {
  const price = livePod(rental)?.price ?? 0
  return rental.cap_usd - rental.spent < price / 2 ? Math.ceil(rental.spent + price) : undefined
}

/** What the rental is doing, in words. `trains`: a training runs on its pod. */
export function rentalText(rental: RunPodRental, trains = false): string {
  const pod = livePod(rental)
  if (!pod) return rental.open ? 'Looking for a free GPU' : 'Ended'
  // the first is nothing to remark on
  const nth =
    rental.pods.length > 1
      ? `, pod ${rental.pods.length} of ${Math.max(rental.pods_tried, rental.pods.length)}`
      : ''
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
      if (rental.stuck) return 'Stopped, with files on it'
      return pod.fetching ? 'Ending, once what it trained is fetched' : 'Ending'
  }
}

/** Which steps sample pictures are of: `steps 250 and 500` */
export function samplesText(steps: number[]): string {
  const named = steps.map((step) => (step ? step.toLocaleString('en-US') : ''))
  const numbered = named.filter(Boolean)
  const last = numbered.pop()
  const after =
    last && (numbered.length ? `steps ${numbered.join(', ')} and ${last}` : `step ${last}`)
  return [steps.includes(0) && 'before the training', after].filter(Boolean).join(', ')
}

/** A training that isn't over. */
export const isLive = ({ state }: Training): boolean =>
  state !== 'done' && state !== 'failed' && state !== 'stopped'

/** The trainings worth showing: those not over, in their turn, then the last few that are, and
 * with `made` every other that has files here. */
export function shownTrainings(newestFirst: Training[], over = 3, made = false): Training[] {
  const live = newestFirst.filter(isLive).reverse()
  const past = newestFirst.filter((t) => !isLive(t))
  return [...live, ...past.filter((t, i) => i < over || (made && t.bytes > 0))]
}

/** How many trainings go before one that waits for the pod there is: those on it, and those that
 * wait longer. None when there is no pod to give it. */
export function aheadOf(
  { id }: Training,
  newestFirst: Training[],
  rental: RunPodRental | null,
): number | undefined {
  const pod = rental?.open ? livePod(rental) : undefined
  if (!pod || pod.state === 'ending') return undefined
  const at = newestFirst.findIndex((t) => t.id === id)
  if (at < 0) return undefined
  return newestFirst.slice(at + 1).filter((t) => isLive(t) && t.state !== 'asked').length
}

/** How far a training is, in words, and what became of what it made. `ahead`: how many go before
 * it on the pod there is (aheadOf). */
export function trainingText(training: Training, ahead?: number): string {
  const files = training.coming
    ? 'being fetched'
    : !training.lost
      ? ''
      : training.loras
        ? 'some of it was lost with its pod'
        : 'lost with its pod'
  return [progressText(training, ahead), files].filter(Boolean).join(' · ')
}

function progressText(training: Training, ahead?: number): string {
  const { state, step, steps, stopping, info, why } = training
  const n = (steps: number) => steps.toLocaleString('en-US')
  if (stopping) return 'Stopping'
  switch (state) {
    case 'asked':
      return `Waits for your approval · ${n(steps)} steps`
    case 'waiting':
      return ahead === undefined
        ? `Waiting for a pod · ${n(steps)} steps`
        : `In line for the pod${ahead ? `, after ${ahead} other${ahead > 1 ? 's' : ''}` : ''} · ${n(steps)} steps`
    case 'sending':
      return 'Being sent to the pod'
    case 'queued':
      return `${(ahead ?? 0) > 1 ? `In line on the pod, after ${ahead} others` : 'Next on the pod'} · ${n(steps)} steps`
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

export interface Estimate {
  ms: number
  cost: number
}

/** What the trainings still take on a pod with this GPU, to its end, by how long those before took:
 * their steps, and the time each needs to load. `begins`: the pod isn't up yet, which the first of
 * them waits for. None when none has run long enough on that GPU. */
export function estimate(
  trainings: Training[],
  price: number,
  pace: TrainingPace | undefined,
  begins: boolean,
): Estimate | undefined {
  if (!pace?.step_ms) return undefined
  const left = trainings.filter(isLive)
  const steps = left.reduce((sum, t) => sum + Math.max(0, t.steps - t.step), 0)
  const load = pace.load_ms ?? 0
  const toLoad = left.filter((t) => t.step === 0).length
  const loads = begins && toLoad ? (pace.start_ms ?? 0) + (toLoad - 1) * load : toLoad * load
  const ms = loads + steps * pace.step_ms + WRAP_UP
  return { ms, cost: (ms / HOUR) * price }
}

/** A cap that leaves room above what is likely: half as much again, in whole fives. */
export const roomyCap = (cost: number): number => Math.min(1000, Math.ceil((cost * 1.5) / 5) * 5)
