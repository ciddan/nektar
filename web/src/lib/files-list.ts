// The Files page's list (views/Files.svelte): every file in the chats, as the server lists them
// (store/files.rs), filtered, searched and put under the day they came.
import type { FileChat, KeptFile } from './server-types'

export type FileFilter = 'all' | 'uploaded' | 'generated' | 'downloaded'

/** Where a file came from, as the filters have it: what the user attached, what Nektar made (the
 * code's files and ComfyUI's pictures), and what a reply's code downloaded. */
function sourceOf(file: KeptFile): Exclude<FileFilter, 'all'> {
  if (file.origin === 'uploaded' || file.origin === 'downloaded') return file.origin
  return 'generated'
}

/** Its name in a chat or in a chat's title has `query` in it. */
function matches(file: KeptFile, query: string) {
  const needle = query.trim().toLowerCase()
  if (!needle) return true
  return [file.name ?? '', ...file.chats.map((chat) => chat.title)].some((text) =>
    text.toLowerCase().includes(needle),
  )
}

/** The files the search finds, under the filter. */
export function shownFiles(files: KeptFile[], filter: FileFilter, query: string): KeptFile[] {
  return files.filter(
    (file) => matches(file, query) && (filter === 'all' || filter === sourceOf(file)),
  )
}

/** How many files the search finds under each filter. */
export function filterCounts(files: KeptFile[], query: string): Record<FileFilter, number> {
  const found = files.filter((file) => matches(file, query))
  const counts = { all: found.length, uploaded: 0, generated: 0, downloaded: 0 }
  for (const file of found) counts[sourceOf(file)]++
  return counts
}

/** What a day is called above its files: Today, Yesterday, else its date. */
export function dayLabel(created: number, now = new Date()): string {
  const day = new Date(created)
  const yesterday = new Date(now)
  yesterday.setDate(now.getDate() - 1)
  if (day.toDateString() === now.toDateString()) return 'Today'
  if (day.toDateString() === yesterday.toDateString()) return 'Yesterday'
  const sameYear = day.getFullYear() === now.getFullYear()
  return day.toLocaleDateString([], {
    day: 'numeric',
    month: 'long',
    ...(sameYear ? {} : { year: 'numeric' }),
  })
}

/** The files under the day they came, in the order given. */
export function byDay(files: KeptFile[], now = new Date()) {
  const days: { label: string; files: KeptFile[] }[] = []
  for (const file of files) {
    const label = dayLabel(file.created, now)
    const last = days.at(-1)
    if (last?.label === label) last.files.push(file)
    else days.push({ label, files: [file] })
  }
  return days
}

/** Everything that goes when it's deleted: a picture the user attached with its original. */
export const hashesOf = (files: KeptFile[]) => files.flatMap((file) => [file.hash, ...file.also])

export const totalSize = (files: KeptFile[]) => files.reduce((sum, file) => sum + file.size, 0)

/** The chats the files are in, each once, with how many of the files each has. */
export function chatsOf(files: KeptFile[]): { chat: FileChat; count: number }[] {
  const chats = new Map<string, { chat: FileChat; count: number }>()
  for (const file of files) {
    for (const chat of file.chats) {
      const seen = chats.get(chat.id)
      if (seen) seen.count++
      else chats.set(chat.id, { chat, count: 1 })
    }
  }
  return [...chats.values()]
}

/** Its name, or what it is when no message named it: a picture the user attached may not be. */
export const displayName = (file: KeptFile) => file.name ?? (file.picture ? 'Picture' : 'File')

export function originLabel(file: KeptFile) {
  const LABELS = {
    uploaded: 'Uploaded',
    code: 'Code',
    comfyui: 'ComfyUI',
    downloaded: 'Downloaded',
  }
  return LABELS[file.origin]
}

/** The icon of where a file came from. */
export const ORIGIN_ICONS = {
  uploaded: 'upload',
  code: 'term',
  comfyui: 'spark2',
  downloaded: 'download',
}
