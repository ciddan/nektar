import { beforeEach, expect, test, vi } from 'vitest'
import type { FileFilter, FilesPage, KeptFile } from './server-types'
import type { FilesAsked } from './store-api'

/** The server's list (store/files.rs), as the stand-in pages it: newest first, by name here. */
const server = vi.hoisted(() => ({
  files: [] as KeptFile[],
  asked: [] as FilesAsked[],
  deleted: [] as string[][],
  /** a page held back until `release` */
  held: null as null | (() => void),
  hold: false,
  /** where a file came from, as the filters have it */
  source: (f: KeptFile) => (f.origin === 'code' || f.origin === 'comfyui' ? 'generated' : f.origin),
}))

vi.mock('./store-api', () => ({
  async getFilesPage(asked: FilesAsked): Promise<FilesPage> {
    server.asked.push(asked)
    if (server.hold) await new Promise<void>((done) => (server.held = done))
    const { source } = server
    const found = server.files.filter((f) => !asked.q || f.name!.includes(asked.q))
    const shown = found.filter((f) => asked.filter === 'all' || source(f) === asked.filter)
    const from = asked.after ? shown.findIndex((f) => f.hash < asked.after!) : 0
    const start = from < 0 ? shown.length : from
    const limit = asked.limit ?? 2
    const files = shown.slice(start, start + limit)
    const counts = { all: found.length, uploaded: 0, generated: 0, downloaded: 0 }
    for (const f of found) counts[source(f)]++
    return {
      files,
      next: start + limit < shown.length ? files.at(-1)!.hash : null,
      counts,
      size: shown.reduce((sum, f) => sum + f.size, 0),
    }
  },
  async deleteStoredFiles(hashes: string[]) {
    server.deleted.push(hashes)
    server.files = server.files.filter((f) => !hashes.includes(f.hash))
  },
}))
vi.mock('./convs.svelte', () => ({
  reloadConversations: async () => {},
  store: {},
  whenSaved: async () => {},
}))
vi.mock('./export', () => ({ saveOriginal: () => {} }))
vi.mock('./files-rail.svelte', () => ({ goToFile: () => {} }))
vi.mock('./router.svelte', () => ({ route: {} }))

const { deleteFiles, files, loadAll, loadFiles, loadMore } = await import('./files.svelte')

const kept = (hash: string, name: string, origin: KeptFile['origin'] = 'uploaded'): KeptFile => ({
  hash,
  also: [],
  name,
  mime: 'text/plain',
  size: 10,
  picture: false,
  width: null,
  height: null,
  origin,
  background: false,
  created: 0,
  chats: [{ id: 'c', title: 'Chat', message: 'm' }],
})

const hashes = () => files.items.map((f) => f.hash)

beforeEach(async () => {
  server.files = [
    kept('h9', 'heron.png'),
    kept('h8', 'table.csv', 'code'),
    kept('h7', 'heron-2.png'),
    kept('h6', 'map.png', 'downloaded'),
    kept('h5', 'heron-3.png', 'comfyui'),
  ]
  server.asked = []
  server.deleted = []
  server.hold = false
  await loadFiles('all', '')
})

test('the first page comes with the counts and size of all the search finds', () => {
  expect(hashes()).toEqual(['h9', 'h8'])
  expect(files.next).toBe('h8')
  expect(files.counts).toEqual({ all: 5, uploaded: 2, generated: 2, downloaded: 1 })
  expect(files.size).toBe(50)
  expect(files.loaded).toBe(true)
})

test('the next pages follow from the last file read, to the end', async () => {
  await loadMore()
  expect(hashes()).toEqual(['h9', 'h8', 'h7', 'h6'])
  await loadMore()
  expect(hashes()).toEqual(['h9', 'h8', 'h7', 'h6', 'h5'])
  expect(files.next).toBeNull()
  await loadMore()
  expect(server.asked).toHaveLength(3)
})

test('a search is the server’s, across pages', async () => {
  await loadFiles('all', 'heron')
  expect(server.asked.at(-1)).toEqual({ filter: 'all', q: 'heron' })
  expect(hashes()).toEqual(['h9', 'h7'])
  expect(files.counts.all).toBe(3)
  await loadMore()
  expect(hashes()).toEqual(['h9', 'h7', 'h5'])
  expect(server.asked.at(-1)).toMatchObject({ q: 'heron', after: 'h7' })
  await loadFiles('generated' as FileFilter, 'heron')
  expect(hashes()).toEqual(['h5'])
})

test('a page read for an earlier search is dropped', async () => {
  server.hold = true
  const earlier = loadMore()
  await vi.waitFor(() => expect(server.held).toBeTruthy())
  const release = server.held!
  server.held = null
  server.hold = false
  await loadFiles('downloaded', '')
  release()
  await earlier
  expect(hashes()).toEqual(['h6'])
  expect(files.loading).toBe(false)
})

test('a file read twice, its place moved since, is shown once', async () => {
  // the next page starts at h8 again, as if a file had moved
  server.files.splice(1, 0, kept('h85', 'late.txt'))
  files.next = 'h9'
  await loadMore()
  expect(hashes()).toEqual(['h9', 'h8', 'h85'])
})

test('a deleted file leaves the list and its counts, and the next page follows on', async () => {
  const shown = files.items[1]!
  expect(await deleteFiles([shown])).toBeNull()
  expect(server.deleted).toEqual([['h8']])
  expect(hashes()).toEqual(['h9'])
  expect(files.counts).toEqual({ all: 4, uploaded: 2, generated: 1, downloaded: 1 })
  expect(files.size).toBe(40)
  await loadMore()
  expect(hashes()).toEqual(['h9', 'h7', 'h6'])
})

test('every page is read to select them all', async () => {
  expect(await loadAll()).toBe(true)
  expect(hashes()).toEqual(['h9', 'h8', 'h7', 'h6', 'h5'])
  expect(server.asked.at(-1)!.limit).toBe(500)
})
