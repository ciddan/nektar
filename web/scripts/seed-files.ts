// Fills a running Nektar with chats full of files, for the Files page with thousands of them:
// pictures the user attached, documents, files a reply's code wrote, pictures ComfyUI made and
// files downloaded, over many days and chats. The e2e tests seed a few hundred small ones with
// it (e2e/files-paging.spec.ts); by hand it seeds a debug build's .dev-data:
//
//     node scripts/seed-files.ts http://127.0.0.1:8790 [FILES] [PICTURE_SIDE]
//
// Every file is different bytes, so none is kept once for two messages.
import { picture, storeRequest, upload } from './seed.ts'

export interface Seeding {
  /** about how many files, in all */
  files: number
  /** the longest side of a picture ComfyUI made, in pixels; the user's are half */
  side: number
  /** the days the chats are spread over, back from now */
  days: number
  /** chats at most */
  chats: number
}

const DEFAULTS: Seeding = { files: 3000, side: 1024, days: 120, chats: 300 }

const TOPICS = [
  'Heron sightings',
  'Garden plans',
  'Kalmar maps',
  'Poster for the fair',
  'Kitchen budget',
  'Bird calls',
  'Lighthouse photos',
  'Moth survey',
  'Bike repair',
  'Pond plants',
  'Recipe box',
  'Old letters',
]

/** One message and the files it names, before they're uploaded. */
interface Planned {
  role: 'user' | 'assistant'
  content: string
  /** pictures the user attached */
  images: { name: string; bytes: Buffer }[]
  files: { name: string; mime: string; bytes: Buffer; url?: string; comfy?: boolean }[]
}

/** The messages of a chat with `count` files, more or less, numbered from `first`. */
function plan(first: number, count: number, side: number): Planned[] {
  const messages: Planned[] = []
  let n = first
  const name = (stem: string, ext: string) => `${stem}-${String(n++).padStart(5, '0')}.${ext}`
  const user = Math.round(side / 2)
  const more = () => n < first + count
  while (more()) {
    const kind = messages.length % 5
    if (kind === 0) {
      messages.push({
        role: 'user',
        content: 'What do you see in these?',
        images: [0, 1].map(() => ({
          name: name('photo', 'png'),
          bytes: picture(n, user, Math.round((user * 3) / 4)),
        })),
        files: [],
      })
    } else if (kind === 1) {
      const doc = name('notes', 'md')
      messages.push({
        role: 'user',
        content: 'Read my notes',
        images: [],
        files: [
          {
            name: doc,
            mime: 'text/markdown',
            bytes: Buffer.from(`# ${doc}\n\n${'Some notes. '.repeat(40)}`),
          },
        ],
      })
    } else if (kind === 2) {
      const csv = name('table', 'csv')
      const chart = name('chart', 'png')
      messages.push({
        role: 'assistant',
        content: 'The code wrote these.',
        images: [],
        files: [
          { name: csv, mime: 'text/csv', bytes: Buffer.from(`file,n\n${csv},${n}\n`.repeat(20)) },
          { name: chart, mime: 'image/png', bytes: picture(n, user, user) },
        ],
      })
    } else if (kind === 3) {
      const tall = n % 3 === 0
      messages.push({
        role: 'assistant',
        content: 'ComfyUI made it.',
        images: [],
        files: [
          {
            name: name('comfy', 'png'),
            mime: 'image/png',
            bytes: picture(n, tall ? Math.round((side * 2) / 3) : side, side),
            comfy: true,
          },
        ],
      })
    } else {
      const file = name('download', 'json')
      messages.push({
        role: 'assistant',
        content: 'Downloaded it.',
        images: [],
        files: [
          {
            name: file,
            mime: 'application/json',
            bytes: Buffer.from(JSON.stringify({ file, n })),
            url: `https://example.com/data/${file}`,
          },
        ],
      })
    }
  }
  return messages
}

/** Runs `work` on every item, `width` at a time. */
async function inParallel<T>(items: T[], width: number, work: (item: T) => Promise<void>) {
  let next = 0
  const worker = async () => {
    while (next < items.length) await work(items[next++]!)
  }
  await Promise.all(Array.from({ length: width }, worker))
}

/** Seeds chats with about `files` files in all; answers how many chats. */
export async function seedFiles(base: string, options: Partial<Seeding> = {}): Promise<number> {
  const { files, side, days, chats } = { ...DEFAULTS, ...options }
  const perChat = Math.max(5, Math.ceil(files / chats))
  const count = Math.ceil(files / perChat)
  const now = Date.now()
  const span = days * 24 * 3600 * 1000
  const indexes = Array.from({ length: count }, (_, i) => i)
  await inParallel(indexes, 6, async (c) => {
    const id = `seed-${c}`
    const title = `${TOPICS[c % TOPICS.length]} ${Math.floor(c / TOPICS.length) + 1}`
    // the first chat the oldest, and each a while after the one before
    const created = Math.round(now - span + (span * c) / count)
    const messages = plan(c * perChat, perChat, side)
    const path = '/conversations/' + encodeURIComponent(id)
    await storeRequest(
      base,
      path,
      'PUT',
      JSON.stringify({ title, created, updated: created, leaf: 'm' + (messages.length - 1) }),
    )
    for (const [position, message] of messages.entries()) {
      const images = await Promise.all(
        message.images.map((image) => upload(base, image.bytes, 'image/png')),
      )
      const kept = await Promise.all(
        message.files.map(async (file) => ({
          name: file.name,
          mime: file.mime,
          size: file.bytes.length,
          hash: await upload(base, file.bytes, file.mime),
          ...(file.url ? { url: file.url } : {}),
        })),
      )
      const made = kept.filter((_, at) => message.files[at]!.comfy).map((file) => file.hash)
      // the user's pictures as the page keeps them: the scaled copy in `images`, its original,
      // here the same bytes, named in `files`
      const originals = message.images.map((image, at) => ({
        name: image.name,
        mime: 'image/png',
        size: image.bytes.length,
        hash: images[at]!,
      }))
      const body = {
        role: message.role,
        content: message.content,
        parent: position ? 'm' + (position - 1) : null,
        created: created + position * 60_000,
        ...(images.length ? { images } : {}),
        ...(kept.length || originals.length ? { files: [...originals, ...kept] } : {}),
        ...(made.length ? { steps: [{ kind: 'image', state: 'done', pictures: made }] } : {}),
      }
      await storeRequest(base, `${path}/messages/m${position}`, 'PUT', JSON.stringify(body))
    }
  })
  return count
}

if (import.meta.main) {
  const [base, files, side] = process.argv.slice(2)
  if (!base) {
    console.error('usage: node scripts/seed-files.ts URL [FILES] [PICTURE_SIDE]')
    process.exit(2)
  }
  const started = performance.now()
  const options: Partial<Seeding> = {}
  if (files) options.files = Number(files)
  if (side) options.side = Number(side)
  const chats = await seedFiles(base.replace(/\/$/, ''), options)
  console.log(`seeded ${chats} chats in ${Math.round((performance.now() - started) / 1000)} s`)
}
