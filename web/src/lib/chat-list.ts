// How the conversation list names its times: Today, Yesterday or Earlier above the chats, and
// beside each one its time, or its date once it's older than yesterday.

const DAY = 864e5

const dayStart = (now: Date) => new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime()

export type Group = 'Today' | 'Yesterday' | 'Earlier'

/** The label a chat last changed at `t` goes under. */
export function group(t: number, now = new Date()): Group {
  const today = dayStart(now)
  return t >= today ? 'Today' : t >= today - DAY ? 'Yesterday' : 'Earlier'
}

/** What a chat's row says of when it last changed: the time, or the date once it's Earlier. */
export const when = (t: number, now = new Date()) =>
  group(t, now) === 'Earlier'
    ? new Date(t).toLocaleDateString()
    : new Date(t).toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' })
