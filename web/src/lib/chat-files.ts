// Every file in a chat, as the files rail shows them: what the user attached, what a reply's code
// wrote or downloaded, and the pictures ComfyUI made, in the reply or in the background. Each message with
// files is a group; a file shows once, in the first message that has it.
import type { Msg, StoredFile } from './convs.svelte'

/** Who made a file: the user, the reply's code, or ComfyUI in the reply or in the background; or
 * where it came from: the web, downloaded for the reply's code. */
export type Origin = 'you' | 'code' | 'comfyui' | 'background' | 'web'

export interface ChatFile {
  hash: string
  /** shown as a picture; anything else is a tile with its type */
  picture: boolean
  origin: Origin
  /** as its message names it; a picture the user attached has only its hash here, its scaled
   * copy */
  file?: StoredFile
}

export interface FileGroup {
  /** the message the files are in */
  message: Msg
  files: ChatFile[]
}

export type Order = 'newest' | 'oldest'

/** The types the page shows as pictures. */
export const PICTURE_TYPES = [
  'image/png',
  'image/jpeg',
  'image/webp',
  'image/gif',
  'image/avif',
  'image/svg+xml',
]

const isPicture = (file: StoredFile) => PICTURE_TYPES.includes(file.mime)

/** The files in `messages`, the branch the chat shows, by message, oldest first. */
export function chatFiles(messages: Msg[]): FileGroup[] {
  const named = new Map(messages.flatMap((m) => m.files ?? []).map((file) => [file.hash, file]))
  // A picture made in the background is on its reply's files and on the note that said it was
  // done: it shows with the note.
  const inNotes = new Set(messages.flatMap((m) => (m.event ? (m.images ?? []) : [])))
  const seen = new Set<string>()
  const groups: FileGroup[] = []
  for (const message of messages) {
    const files = filesOf(message, named, inNotes).filter((file) => {
      if (seen.has(file.hash)) return false
      seen.add(file.hash)
      return true
    })
    if (files.length) groups.push({ message, files })
  }
  return groups
}

function filesOf(m: Msg, named: Map<string, StoredFile>, inNotes: Set<string>): ChatFile[] {
  if (m.event) {
    return (m.images ?? []).map((hash) => ({
      hash,
      picture: true,
      origin: 'background',
      file: named.get(hash),
    }))
  }
  if (m.role === 'user') {
    return [
      ...(m.images ?? []).map((hash): ChatFile => ({ hash, picture: true, origin: 'you' })),
      // the original of an attached picture: the picture shows already, by its scaled copy
      ...(m.files ?? [])
        .filter((file) => !isPicture(file))
        .map((file): ChatFile => ({ hash: file.hash, picture: false, origin: 'you', file })),
    ]
  }
  const made = new Map<string, Origin>()
  for (const step of m.steps ?? []) {
    if (step.kind !== 'image') continue
    for (const hash of step.pictures ?? [])
      made.set(hash, step.background ? 'background' : 'comfyui')
  }
  return (m.files ?? [])
    .filter((file) => !inNotes.has(file.hash))
    .map((file) => ({
      hash: file.hash,
      picture: isPicture(file),
      origin: made.get(file.hash) ?? (file.url ? 'web' : 'code'),
      file,
    }))
}

/** The groups in `order`: newest first turns the files in each group around too. */
export function ordered(groups: FileGroup[], order: Order): FileGroup[] {
  if (order === 'oldest') return groups
  return groups.toReversed().map((group) => ({ ...group, files: group.files.toReversed() }))
}

/** Who made a group's files, as its heading says. */
export function groupLabel({ message, files }: FileGroup): string {
  // a note is the user's role, as the model reads it, but not the user's
  if (message.role === 'user' && !message.event) return 'You'
  const origins = new Set(files.map((file) => file.origin))
  if (origins.size === 1 && origins.has('background')) return 'Made in the background'
  if (origins.size === 1 && origins.has('web')) return 'Downloaded'
  const comfy = origins.has('comfyui') || origins.has('background')
  const parts = [
    comfy && 'ComfyUI',
    origins.has('code') && 'code',
    origins.has('web') && 'downloads',
  ]
  const [first = 'Code', ...rest] = parts.filter((part) => part !== false)
  const label = rest.length
    ? `${[first, ...rest.slice(0, -1)].join(', ')} and ${rest.at(-1)}`
    : first
  return label[0]!.toUpperCase() + label.slice(1)
}

/** A file's type in a few letters, for its tile: from its name, else its media type. */
export function fileTag(file: StoredFile): string {
  const extension = /\.([a-z0-9]{1,4})$/i.exec(file.name)?.[1]
  if (extension) return extension.toUpperCase()
  const subtype = file.mime.split('/')[1] ?? ''
  return /^[a-z0-9]{1,4}$/i.test(subtype) ? subtype.toUpperCase() : 'FILE'
}

/** A file's name, as its tile and the lightbox give it. */
export function fileName(file: ChatFile): string {
  if (file.file) return file.file.name
  return file.origin === 'you' ? 'Your picture' : 'Picture'
}
