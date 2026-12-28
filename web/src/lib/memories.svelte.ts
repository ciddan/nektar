// What the model keeps between chats (docs/memories.md): the user's list of it in Settings, and
// what the model did to it, or asked to do, as a reply's steps and cards show it. The server keeps
// them (store/memories.rs, store/memory_changes.rs) and gives them to the model; the page only
// shows and changes them.
import { tick } from 'svelte'
import { projects, pathName } from './projects.svelte'
import { treeOrder } from './project-tree'
import type { Memory, MemoryChange, MemoryText } from './server-types'
import {
  deleteMemory,
  getMemories,
  getMemoryChange,
  postMemory,
  postMemoryApproval,
  postMemoryDiscard,
  postMemoryRestore,
  postMemoryUndo,
  putMemory,
  removeMemory,
} from './store-api'
import { afterWrites } from './store-writes.svelte'

export const memories = $state({
  /** those in use, by number */
  list: [] as Memory[],
  /** those removed, the latest first */
  removed: [] as Memory[],
  /** what waits for the user, the oldest first */
  waiting: [] as MemoryChange[],
  /** those that don't fit at the start of a chat, by its project; under "" for a chat in none */
  leftOut: {} as Record<string, number[]>,
  /** the list has been read once */
  loaded: false,
  error: null as string | null,
  /** what the model did, by the change's id, as last read; null for one no longer kept */
  changes: {} as Record<string, MemoryChange | null>,
})

export const reason = (error: unknown) => (error instanceof Error ? error.message : String(error))

/** each list asked for, so that an answer overtaken by a later one is dropped */
let asked = 0

export async function loadMemories() {
  const mine = ++asked
  try {
    const read = await getMemories()
    if (mine !== asked) return
    memories.list = read.memories
    memories.removed = read.removed
    memories.waiting = read.waiting
    memories.leftOut = read.left_out as Record<string, number[]>
    memories.loaded = true
    memories.error = null
  } catch (error) {
    if (mine === asked) memories.error = `Couldn’t read the memories. ${reason(error)}`.trim()
  }
}

/** Reads the list again once the settings changed here are saved: which memories fit follows the
 * budget. */
export async function loadAfterSettings() {
  await tick()
  await afterWrites('settings')
  await loadMemories()
}

/** Runs a change to the memories, then reads the list again, changed or refused. */
async function change<T>(work: () => Promise<T>): Promise<T> {
  try {
    return await work()
  } finally {
    await loadMemories()
  }
}

export const addMemory = (memory: MemoryText) => change(() => postMemory(memory))
export const editMemory = (id: number, memory: MemoryText) => change(() => putMemory(id, memory))
export const forgetMemory = (id: number) => change(() => removeMemory(id))
export const restoreMemory = (id: number) => change(() => postMemoryRestore(id))
export const deleteForGood = (id: number) => change(() => deleteMemory(id))

/** the changes being read, so that a step and its card read one once */
const reading = new Map<string, Promise<void>>()

/** Reads a change of the model's, unless it was; with `again`, as it is now. */
export function readChange(id: string, again = false): Promise<void> {
  if (!again && id in memories.changes) return Promise.resolve()
  const under = reading.get(id)
  if (under) return under
  const read = getMemoryChange(id)
    .then((got) => void (memories.changes[id] = got))
    .catch(() => {
      // gone with its chat's record, or not reachable now: the step says what it did without it
      if (!(id in memories.changes)) memories.changes[id] = null
    })
    .finally(() => reading.delete(id))
  reading.set(id, read)
  return read
}

/** Settles a change; refused, it is read again, as it may have been settled elsewhere. */
async function settle(id: string, work: () => Promise<MemoryChange>) {
  try {
    memories.changes[id] = await change(work)
  } catch (error) {
    await readChange(id, true)
    throw error
  }
}

export const undoChange = (id: string) => settle(id, () => postMemoryUndo(id))
export const approveChange = (id: string, edited: MemoryText | null = null) =>
  settle(id, () => postMemoryApproval(id, edited))
export const discardChange = (id: string) => settle(id, () => postMemoryDiscard(id))

/** Where a memory applies, in words. */
export function placeName(projectId: string | null): string {
  if (!projectId) return 'Everywhere'
  return pathName({ projectId } as Parameters<typeof pathName>[0]) || 'A project'
}

/** Where a memory may apply: every project, each with its path, in the sidebar's order. */
export const places = () =>
  treeOrder(projects.list).map(({ project }) => ({
    id: project.id,
    name: placeName(project.id),
  }))
