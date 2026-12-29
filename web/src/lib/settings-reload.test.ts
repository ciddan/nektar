import { flushSync } from 'svelte'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import type { Settings } from './settings.svelte'

/** The server's settings, which another page changes too, with a hold on each write. */
const server = vi.hoisted(() => ({
  stored: {} as Partial<Settings>,
  reads: 0,
  /** what a read waits for before it is answered, with the settings as they were when it came */
  held: undefined as Promise<void> | undefined,
  /** the writes on their way: each reaches the server, or fails, when told to */
  writes: [] as { arrive: () => void; fail: () => void }[],
}))

vi.mock('./store-api', () => ({
  async getSettings() {
    server.reads++
    const read = { ...server.stored }
    await server.held
    return read
  },
  patchSettings: (changed: Partial<Settings>) =>
    new Promise<void>((resolve, reject) => {
      server.writes.push({
        arrive() {
          Object.assign(server.stored, changed)
          resolve()
        },
        fail: () => reject(new Error('no network')),
      })
    }),
}))
vi.stubGlobal('document', { documentElement: { dataset: {} } })

const { loadSettings, settings } = await import('./settings.svelte')
const { reloadSettings, watchSettings } = await import('./settings-sync.svelte')

let stop: () => void

beforeEach(async () => {
  server.stored = { theme: 'dark', binDays: 3 }
  server.writes = []
  await loadSettings()
  stop = watchSettings()
  flushSync()
  server.reads = 0
})

afterEach(() => stop())

/** The user changes a setting, and the page sends it. */
async function change(changed: Partial<Settings>) {
  Object.assign(settings, changed)
  flushSync()
}

test('a page back in front while its change is on its way reads the settings once that is saved', async () => {
  await change({ theme: 'light' })
  expect(server.writes).toHaveLength(1)
  server.stored.binDays = 7 // on another page
  await reloadSettings()
  // the server's copy may be older than the change
  expect(server.reads).toBe(0)
  server.writes[0]!.arrive()
  await vi.waitFor(() => expect(settings.binDays).toBe(7))
  expect(settings.theme).toBe('light')
  expect(server.reads).toBe(1)
  // reading them sent nothing back
  flushSync()
  expect(server.writes).toHaveLength(1)
})

test('it waits for a change made meanwhile too, and for one that failed to be saved', async () => {
  await change({ theme: 'light' })
  await reloadSettings()
  await change({ mascot: false })
  server.stored.binDays = 7
  server.writes[0]!.arrive()
  await vi.waitFor(() => expect(server.writes).toHaveLength(2))
  server.writes[1]!.fail()
  await Promise.resolve()
  expect(server.reads).toBe(0)
  await change({ memories: false })
  await vi.waitFor(() => expect(server.writes).toHaveLength(3))
  server.writes[2]!.arrive()
  await vi.waitFor(() => expect(settings.binDays).toBe(7))
  expect(server.reads).toBe(1)
  expect(settings).toMatchObject({ theme: 'light', mascot: false, memories: false })
})

test('of two reads, the later one’s settings stay, whichever is answered last', async () => {
  let answer = () => {}
  server.held = new Promise((resolve) => (answer = resolve))
  const first = reloadSettings()
  server.held = undefined
  server.stored.binDays = 7
  await reloadSettings()
  expect(settings.binDays).toBe(7)
  answer()
  await first
  expect(settings.binDays).toBe(7)
})
