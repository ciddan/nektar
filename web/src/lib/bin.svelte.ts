// The bin: a chat deleted from the list waits here, with everything it had, until the user
// restores it or deletes it for good, empties the bin, or the days Settings give pass, when the
// server deletes it by itself (store/bin.rs). What happens here shows at once; the server is told
// after the chat's own writes still on the way.
import { binConv, deleteConv, PROJECTS_QUEUE, restoreConv, whenSaved } from './convs.svelte'
import type { ConvSummary } from './conv-types'
import { chatsUnder, deleteProject, loadProjects, projects } from './projects.svelte'
import type { BinnedChat } from './server-types'
import { emptyBin as emptyOnServer, getBin } from './store-api'
import { afterWrites, queueWrite } from './store-writes.svelte'

export const bin = $state({
  /** the latest binned first */
  chats: [] as BinnedChat[],
  /** the server's bin has been read once */
  loaded: false,
})

/** The latest reading of the bin: only its answer is shown, not one that comes back after. */
let reading = 0

/** Reads the bin again: those whose days are up are gone from it. */
export async function loadBin() {
  const mine = ++reading
  try {
    const chats = await getBin()
    if (mine !== reading) return
    bin.chats = chats
    bin.loaded = true
  } catch {
    // it stays as it was; the next focus reads it again
  }
}

/** A chat as the bin lists it, binned now. */
const binnedNow = (conv: ConvSummary): BinnedChat => ({
  id: conv.id,
  title: conv.title,
  created: conv.created,
  updated: conv.updated,
  promptId: conv.promptId,
  binned: Date.now(),
  projectId: conv.projectId ?? null,
})

/** Puts a chat in the bin, unless a reply is being written in it. Answers it as the bin lists
 * it, or none when it didn't go. */
export function toBin(conv: ConvSummary): BinnedChat | undefined {
  if (!binConv(conv.id, loadBin)) return undefined
  const binned = binnedNow(conv)
  bin.chats = [binned, ...bin.chats.filter((c) => c.id !== conv.id)]
  return binned
}

/** Deletes a project and the projects inside it; its chats go to the bin. */
export function binProject(id: string) {
  const chats = chatsUnder(id)
  deleteProject(id)
  const ids = new Set(chats.map((c) => c.id))
  bin.chats = [...chats.map(binnedNow), ...bin.chats.filter((c) => !ids.has(c.id))]
  queueWrite(PROJECTS_QUEUE, { label: 'the bin', run: loadBin })
}

/** Takes a chat out of the bin, back into its project if that is still there. */
export function restore(chat: BinnedChat) {
  bin.chats = bin.chats.filter((c) => c.id !== chat.id)
  const { id, title, created, updated, promptId } = chat
  // back into its project, as the server puts it, when that is still there
  const projectId = projects.list.some((p) => p.id === chat.projectId) ? chat.projectId : null
  restoreConv({ id, title, created, updated, promptId, projectId }, async () => {
    await loadProjects()
    await loadBin()
  })
}

/** Deletes a chat in the bin for good. */
export function deleteForGood(id: string) {
  bin.chats = bin.chats.filter((c) => c.id !== id)
  deleteConv(id)
}

/** Deletes every chat in the bin for good, those on their way to it included. */
export function emptyBin() {
  const ids = bin.chats.map((c) => c.id)
  bin.chats = []
  queueWrite('bin', {
    label: 'the bin',
    async run() {
      await Promise.all([afterWrites(PROJECTS_QUEUE), ...ids.map(whenSaved)])
      await emptyOnServer(ids)
      await loadBin()
    },
  })
}
