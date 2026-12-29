// How a time is told: the time of day, and the day as whoever looks at it now would say it.

/** The time of day, as "14:05". */
export const timeOfDay = (t: number): string =>
  new Date(t).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })

export type Day = 'Today' | 'Yesterday' | 'Earlier'

/** Which day `t` is on, seen from `now`. By the calendar: a day may be 23 or 25 hours long. */
export function dayOf(t: number, now = new Date()): Day {
  const daysAgo = (days: number) =>
    new Date(now.getFullYear(), now.getMonth(), now.getDate() - days).getTime()
  if (t >= daysAgo(0)) return 'Today'
  return t >= daysAgo(1) ? 'Yesterday' : 'Earlier'
}
