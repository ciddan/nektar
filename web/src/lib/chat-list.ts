import { dayOf, timeOfDay } from './dates'

/** What a chat's row in the conversation list says of when it last changed: the time, or the date
 * once it's older than yesterday. */
export const when = (t: number, now = new Date()) =>
  dayOf(t, now) === 'Earlier' ? new Date(t).toLocaleDateString() : timeOfDay(t)
