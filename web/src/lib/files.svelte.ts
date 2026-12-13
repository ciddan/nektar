// The Files page's files (views/Files.svelte): loaded from the server each time the page opens,
// deleted from every chat they're in, and shown in a chat.
import { tick } from 'svelte'
import { reloadConversations, store, whenSaved } from './convs.svelte'
import { saveOriginal } from './export'
import { goToFile } from './files-rail.svelte'
import { chatsOf, displayName, hashesOf } from './files-list'
import { RequestError } from './http'
import { route } from './router.svelte'
import type { FileChat, KeptFile } from './server-types'
import { deleteStoredFiles, getFiles } from './store-api'

export const files = $state({
  items: [] as KeptFile[],
  loaded: false,
  error: '',
})

export async function loadFiles() {
  try {
    files.items = await getFiles()
    files.error = ''
  } catch {
    files.error = 'Couldn’t load the files.'
  } finally {
    files.loaded = true
  }
}

/** Deletes files from every chat they're in. The chats' writes from this page go first, and the
 * open chat is read again after. Answers why not, when the server refuses. */
export async function deleteFiles(list: KeptFile[]): Promise<string | null> {
  const chats = chatsOf(list).map(({ chat }) => chat.id)
  await Promise.all(chats.map(whenSaved))
  try {
    await deleteStoredFiles(hashesOf(list))
  } catch (error) {
    return error instanceof RequestError ? error.message : 'Couldn’t delete the files.'
  }
  const gone = new Set(list.map((file) => file.hash))
  files.items = files.items.filter((file) => !gone.has(file.hash))
  await reloadConversations(chats).catch(() => {})
  return null
}

/** Saves a file as it was kept: a picture the user attached as its original. */
export function saveFile(file: KeptFile) {
  void saveOriginal({
    name: displayName(file),
    mime: file.mime,
    size: file.size,
    hash: file.also[0] ?? file.hash,
  })
}

const frame = () => new Promise((resolve) => requestAnimationFrame(resolve))

/** Opens a chat the file is in, at the file. */
export async function showInChat(chat: FileChat, hash: string) {
  location.hash = '#chat/' + encodeURIComponent(chat.id)
  // the address is followed, and the chat read, in a moment
  const until = Date.now() + 5000
  while (Date.now() < until) {
    if (route.view === 'chat' && store.cur?.id === chat.id && !store.loading) break
    await frame()
  }
  await tick()
  // after the chat has scrolled to its end, as it does when it opens
  await frame()
  await frame()
  goToFile(chat.message, hash)
}
