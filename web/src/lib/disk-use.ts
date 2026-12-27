// What Settings' "Disk use" says of the sizes the server measured (disk_use.rs): the kinds of
// what Nektar keeps, each with its share of the bar, and how long ago the folders were measured.
import type { DiskParts } from './server-types'

export interface Part {
  key: keyof DiskParts
  label: string
  /** the bar's and the legend's color */
  color: string
  bytes: number
  /** its share of the whole, 0 to 1 */
  share: number
}

const PARTS: { key: keyof DiskParts; label: string; color: string }[] = [
  { key: 'models', label: 'Models', color: 'var(--ink-muted)' },
  { key: 'files', label: 'Files in chats and documents', color: 'var(--cx-7)' },
  { key: 'repos', label: 'Repositories', color: 'var(--cx-3)' },
  { key: 'code', label: 'Packages, their cache and scratch', color: 'var(--cx-2)' },
  { key: 'trainings', label: 'Trained LoRAs', color: 'var(--cx-4)' },
  { key: 'database', label: 'Database and backups', color: 'var(--cx-5)' },
  { key: 'other', label: 'Previews and other', color: 'var(--line)' },
]

/** The kinds, in the bar's order, each with its share of `parts`' total. */
export function diskParts(parts: DiskParts): Part[] {
  const total = PARTS.reduce((sum, { key }) => sum + parts[key], 0)
  return PARTS.map((part) => ({
    ...part,
    bytes: parts[part.key],
    share: total ? parts[part.key] / total : 0,
  }))
}

const MINUTE = 60 * 1000
const HOUR = 60 * MINUTE

/** How long ago `measured` was, as the card says it: "just now", "3 minutes ago". */
export function measuredAgo(measured: number, now: number): string {
  const ago = Math.max(0, now - measured)
  if (ago < MINUTE) return 'just now'
  if (ago < HOUR) {
    const minutes = Math.floor(ago / MINUTE)
    return minutes === 1 ? '1 minute ago' : `${minutes} minutes ago`
  }
  const hours = Math.floor(ago / HOUR)
  return hours === 1 ? '1 hour ago' : `${hours} hours ago`
}
