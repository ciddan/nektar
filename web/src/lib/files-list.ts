// The Files page's list (views/Files.svelte): the files as the server lists them, a page at a
// time (store/files.rs), put under the day they came.
import type { FileChat, KeptFile } from './server-types'

/** Where a file came from, as the filters have it (store/files.rs, `FileFilter`): what the user
 * attached, what Nektar made (the code's files and ComfyUI's pictures), and what a reply's code
 * downloaded. */
export function sourceOf(file: KeptFile): 'uploaded' | 'generated' | 'downloaded' {
  if (file.origin === 'uploaded' || file.origin === 'downloaded') return file.origin
  return 'generated'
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
