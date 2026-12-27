// What Settings says of a GPU rented from RunPod.
import type { RunPodDownload, RunPodPod, RunPodRental } from './server-types'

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

/** What the rental is doing, in words. */
export function rentalText(rental: RunPodRental): string {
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
      return 'Ready to train'
    default:
      return 'Ending'
  }
}

/** What it has cost and may cost, and which pod does. */
export function costText(rental: RunPodRental): string {
  const pod = livePod(rental)
  const cost = `${dollars(rental.spent)} of at most ${dollars(rental.cap_usd)}`
  const of = pod ? [`${dollars(pod.price)} an hour`, pod.data_center, pod.name] : []
  return [cost, ...of].filter(Boolean).join(' · ')
}
