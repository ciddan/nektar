// What the user has attached to the message they are writing: pictures and documents, both read
// here in the page (documents.ts). Both go with the next message sent. They are part of the open
// chat's draft (drafts.svelte.ts); one still being read when another chat is opened lands in the
// draft it was attached to. While "Running code" is on, each file's original is kept
// too, its bytes unchanged, for the sandbox and to save again; the model is never sent it. A file
// the page can't read (an archive, a spreadsheet...) is then attached for code alone.
import type { Doc, Msg, StoredFile } from './convs.svelte'
import { readDocument } from './documents'
import { attachmentId, composer, type Draft, type PendingDoc } from './drafts.svelte'
import { engine, readsImages, refresh } from './engine.svelte'
import { codeOn } from './sandbox.svelte'
import { settings } from './settings.svelte'
import { MAX_ORIGINAL, uploadOriginal, uploadPicture } from './store-api'
import { byteSize } from './util'

/** the longer side of an attached picture: larger ones are scaled down before sending */
const IMAGE_SIDE = 1280

/** what the file picker offers for documents (see documents.ts) */
export const DOC_TYPES =
  '.pdf,.docx,.odt,.pptx,.txt,.md,.markdown,.csv,.tsv,.json,.jsonl,.html,.htm,.xml,.log,.yaml,.yml,' +
  '.toml,.ini,.py,.js,.ts,.c,.h,.cpp,.java,.go,.rs,.sh,.sql,.tex,.rst,.srt,text/*'

/** Roughly how many tokens a text is: about 3.6 characters a token. */
const tokenEstimate = (text: string) => Math.round(text.length / 3.6)

export const hasAttachments = ({ images, docs } = composer.draft) =>
  images.length > 0 || docs.some((d) => d.state === 'ready')

export const stillReading = ({ readingImages, docs } = composer.draft) =>
  readingImages > 0 || docs.some((d) => d.state === 'reading')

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

/** The file as it is, kept in the store while "Running code" is on; none if it is off,
 * or the file too large or not kept, which `say` reports. */
async function keepOriginal(file: File, say: (message: string) => void) {
  if (!codeOn()) return undefined
  if (file.size > MAX_ORIGINAL) {
    say(`${file.name} is too large to keep as it is (at most ${MAX_ORIGINAL >> 20} MB).`)
    return undefined
  }
  try {
    return await uploadOriginal(file)
  } catch (error) {
    say(
      `Couldn’t keep ${file.name} as it is. ${error instanceof Error ? error.message : ''}`.trim(),
    )
    return undefined
  }
}

/** Attaches pictures, for a model that reads them. `say` reports a problem to the user. */
export async function addImages(files: File[], say: (message: string) => void) {
  if (!files.length) return
  const draft = composer.draft
  draft.readingImages++
  try {
    if (!engine.online && !engine.error) await refresh()
  } finally {
    draft.readingImages--
  }
  if (!readsImages()) return say("This model doesn't read images.")
  for (const file of files) {
    draft.readingImages++
    try {
      const [hash, original] = await Promise.all([
        readImage(file).then(uploadPicture),
        keepOriginal(file, say),
      ])
      draft.images.push({ id: attachmentId(), name: file.name, hash, original })
    } catch (error) {
      say(`Couldn’t attach ${file.name}. ${error instanceof Error ? error.message : ''}`.trim())
    } finally {
      draft.readingImages--
    }
  }
}

/** Whether a document is attached only for code to open: the page couldn't read it, so the model
 * is sent no text of it, only its name in /work/in. */
const forCodeOnly = (d: PendingDoc) =>
  d.state === 'ready' && !d.text && !d.images.length && !!d.original

/** Attaches documents; each shows as reading until its text is read. One the page can't read (an
 * archive, a spreadsheet, a database...) is attached for code to open, when its original was kept;
 * else it is refused. */
export async function addDocs(files: File[], say: (message: string) => void) {
  const draft = composer.draft
  await Promise.all(
    files.map(async (file) => {
      const id = attachmentId()
      draft.docs.push({
        id,
        name: file.name,
        state: 'reading',
        text: '',
        pages: 0,
        images: [],
        note: '',
      })
      // the reactive copy, to fill in once read (gone if the user removed it meanwhile)
      const doc = () => draft.docs.find((d) => d.id === id)
      // never rejects: it says what went wrong
      const kept = keepOriginal(file, say)
      try {
        const [read, original] = await Promise.all([readDocument(file), kept])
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
          original,
        })
        if (d.images.length && !readsImages())
          say('Some pages are scans: only a model that reads images can see them.')
      } catch (e) {
        const why = e instanceof Error ? e.message : String(e)
        const original = await kept
        const d = doc()
        if (!d) return
        if (original) {
          Object.assign(d, { state: 'ready', note: `Not read here (${why}): code can open it.` })
          d.original = original
          return
        }
        d.state = 'failed'
        d.note = why
        say(`Couldn't read ${file.name}: ${why}${codeCould()}`)
        setTimeout(() => remove(id, draft), 5000)
      }
    }),
  )
}

/** What would let code open a file the page can't read, when code can't now. */
function codeCould() {
  if (codeOn()) return ''
  if (settings.advancedTools) return '. With Podman installed, code could open it.'
  return '. With Running code on in Settings, code could open it.'
}

/** Files dropped or pasted: pictures as pictures, anything else as a document. */
export function addFiles(files: File[], say: (message: string) => void) {
  const pictures = files.filter((f) => f.type.startsWith('image/'))
  const others = files.filter((f) => !f.type.startsWith('image/'))
  if (pictures.length) addImages(pictures, say)
  if (others.length) addDocs(others, say)
}

export function remove(id: number, draft: Draft = composer.draft) {
  draft.images = draft.images.filter((i) => i.id !== id)
  draft.docs = draft.docs.filter((d) => d.id !== id)
}

/** The attachments for the message being sent, which leave the composer. Scanned pages go as
 * pictures only to a model that reads them. */
export function take(): Pick<Msg, 'images' | 'docs' | 'files'> {
  const draft = composer.draft
  const ready = draft.docs.filter((d) => d.state === 'ready')
  // one for code only has no text for the model: the server names its original in /work/in
  const docs: Doc[] = ready
    .filter((d) => !forCodeOnly(d))
    .map((d) => ({ name: d.name, pages: d.pages, text: d.text }))
  const images = [
    ...draft.images.map((i) => i.hash),
    ...(readsImages() ? ready.flatMap((d) => d.images) : []),
  ]
  const files: StoredFile[] = [...draft.images, ...ready].flatMap(({ name, original }) =>
    original ? [{ name, ...original }] : [],
  )
  draft.images = []
  draft.docs = []
  return {
    ...(images.length ? { images } : {}),
    ...(docs.length ? { docs } : {}),
    ...(files.length ? { files } : {}),
  }
}

/** A document chip's details: pages, size in tokens, scans. */
export function docLabel(d: PendingDoc): string {
  if (d.state === 'reading') return 'reading...'
  if (d.state === 'failed') return "couldn't read"
  if (forCodeOnly(d)) return `for code · ${byteSize(d.original!.size)}`
  const parts: string[] = []
  if (d.pages) parts.push(`${d.pages} ${d.pages === 1 ? 'page' : 'pages'}`)
  if (d.text) parts.push(`~${tokenEstimate(d.text).toLocaleString('en-US')} tokens`)
  if (d.images.length) parts.push(`${d.images.length} ${d.images.length === 1 ? 'scan' : 'scans'}`)
  return parts.join(' · ')
}
