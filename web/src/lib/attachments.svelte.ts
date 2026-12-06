// What the user has attached to the message they are writing: pictures and documents, both read
// here in the page (documents.ts). Both go with the next message sent.
import type { Doc, Msg } from './convs.svelte'
import { readDocument } from './documents'
import { engine, readsImages, refresh } from './engine.svelte'
import { uploadPicture } from './store-api'

/** the longer side of an attached picture: larger ones are scaled down before sending */
const IMAGE_SIDE = 1280

/** what the file picker offers for documents (see documents.ts) */
export const DOC_TYPES =
  '.pdf,.docx,.odt,.pptx,.txt,.md,.markdown,.csv,.tsv,.json,.jsonl,.html,.htm,.xml,.log,.yaml,.yml,' +
  '.toml,.ini,.py,.js,.ts,.c,.h,.cpp,.java,.go,.rs,.sh,.sql,.tex,.rst,.srt,text/*'

export interface PendingImage {
  id: number
  name: string
  /** the hash of the scaled JPEG in the store */
  hash: string
}

export interface PendingDoc {
  id: number
  name: string
  state: 'reading' | 'ready' | 'failed'
  text: string
  pages: number
  /** scanned pages, as pictures */
  images: string[]
  /** the reader's note, or why the file could not be read */
  note: string
}

export const attachments = $state({
  images: [] as PendingImage[],
  docs: [] as PendingDoc[],
  /** pictures still being read */
  readingImages: 0,
})

let nextId = 1

/** Roughly how many tokens a text is: about 3.6 characters a token. */
export const tokenEstimate = (text: string) => Math.round(text.length / 3.6)

export const hasAttachments = () =>
  attachments.images.length > 0 || attachments.docs.some((d) => d.state === 'ready')

export const stillReading = () =>
  attachments.readingImages > 0 || attachments.docs.some((d) => d.state === 'reading')

/** A JPEG with its longer side at most IMAGE_SIDE. */
async function readImage(file: File): Promise<Blob> {
  const bitmap = await createImageBitmap(file)
  const scale = Math.min(1, IMAGE_SIDE / Math.max(bitmap.width, bitmap.height))
  const canvas = document.createElement('canvas')
  canvas.width = Math.max(1, Math.round(bitmap.width * scale))
  canvas.height = Math.max(1, Math.round(bitmap.height * scale))
  canvas.getContext('2d')!.drawImage(bitmap, 0, 0, canvas.width, canvas.height)
  bitmap.close()
  return new Promise((resolve, reject) => {
    canvas.toBlob(
      (blob) => (blob ? resolve(blob) : reject(new Error('Couldn’t encode the image.'))),
      'image/jpeg',
      0.9,
    )
  })
}

/** Attaches pictures, for a model that reads them. `say` reports a problem to the user. */
export async function addImages(files: File[], say: (message: string) => void) {
  if (!files.length) return
  if (!engine.online && !engine.error) {
    attachments.readingImages++
    try {
      await refresh()
    } finally {
      attachments.readingImages--
    }
  }
  if (!readsImages()) return say("This model doesn't read images.")
  for (const file of files) {
    attachments.readingImages++
    try {
      const hash = await uploadPicture(await readImage(file))
      attachments.images.push({ id: nextId++, name: file.name, hash })
    } catch (error) {
      say(`Couldn’t attach ${file.name}. ${error instanceof Error ? error.message : ''}`.trim())
    } finally {
      attachments.readingImages--
    }
  }
}

/** Attaches documents; each shows as reading until its text is read. */
export async function addDocs(files: File[], say: (message: string) => void) {
  await Promise.all(
    files.map(async (file) => {
      const id = nextId++
      attachments.docs.push({
        id,
        name: file.name,
        state: 'reading',
        text: '',
        pages: 0,
        images: [],
        note: '',
      })
      // the reactive copy, to fill in once read (gone if the user removed it meanwhile)
      const doc = () => attachments.docs.find((d) => d.id === id)
      try {
        const read = await readDocument(file)
        if (!doc()) return
        const images = await Promise.all(
          read.images.map(async (url) => {
            const picture = await (await fetch(url)).blob()
            return uploadPicture(picture)
          }),
        )
        const d = doc()
        if (!d) return
        Object.assign(d, {
          state: 'ready',
          text: read.text,
          pages: read.pages,
          images,
          note: read.note,
        })
        if (d.images.length && !readsImages())
          say('Some pages are scans: only a model that reads images can see them.')
      } catch (e) {
        const d = doc()
        if (!d) return
        d.state = 'failed'
        d.note = e instanceof Error ? e.message : String(e)
        say(`Couldn't read ${file.name}: ${d.note}`)
        setTimeout(() => remove(id), 5000)
      }
    }),
  )
}

/** Files dropped or pasted: pictures as pictures, anything else as a document. */
export function addFiles(files: File[], say: (message: string) => void) {
  const pictures = files.filter((f) => f.type.startsWith('image/'))
  const others = files.filter((f) => !f.type.startsWith('image/'))
  if (pictures.length) addImages(pictures, say)
  if (others.length) addDocs(others, say)
}

export function remove(id: number) {
  attachments.images = attachments.images.filter((i) => i.id !== id)
  attachments.docs = attachments.docs.filter((d) => d.id !== id)
}

/** The attachments for the message being sent, which leave the composer. Scanned pages go as
 * pictures only to a model that reads them. */
export function take(): Pick<Msg, 'images' | 'docs'> {
  const ready = attachments.docs.filter((d) => d.state === 'ready')
  const docs: Doc[] = ready.map((d) => ({ name: d.name, pages: d.pages, text: d.text }))
  const images = [
    ...attachments.images.map((i) => i.hash),
    ...(readsImages() ? ready.flatMap((d) => d.images) : []),
  ]
  attachments.images = []
  attachments.docs = []
  return {
    ...(images.length ? { images } : {}),
    ...(docs.length ? { docs } : {}),
  }
}

/** A document chip's details: pages, size in tokens, scans. */
export function docLabel(d: PendingDoc): string {
  if (d.state === 'reading') return 'reading...'
  if (d.state === 'failed') return "couldn't read"
  const parts: string[] = []
  if (d.pages) parts.push(`${d.pages} ${d.pages === 1 ? 'page' : 'pages'}`)
  if (d.text) parts.push(`~${tokenEstimate(d.text).toLocaleString('en-US')} tokens`)
  if (d.images.length) parts.push(`${d.images.length} ${d.images.length === 1 ? 'scan' : 'scans'}`)
  return parts.join(' · ')
}
