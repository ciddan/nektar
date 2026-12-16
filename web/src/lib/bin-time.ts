// When a chat in the bin goes for good: the days Settings give after it was binned, as the
// server counts them (store/bin.rs).

const HOUR = 60 * 60 * 1000
const DAY = 24 * HOUR

/** When a chat binned at `binned` goes for good, with `days` set. */
export const goesAt = (binned: number, days: number) => binned + days * DAY

/** How long until then, as the bin says it: "in 3 days", "in 5 hours", "within the hour". */
export function goesIn(binned: number, days: number, now: number): string {
  const left = goesAt(binned, days) - now
  // rounded up: a chat binned now with three days set goes in 3 days
  if (left > 2 * DAY) return `in ${Math.ceil(left / DAY)} days`
  if (left > HOUR) return `in ${Math.ceil(left / HOUR)} hours`
  return 'within the hour'
}
