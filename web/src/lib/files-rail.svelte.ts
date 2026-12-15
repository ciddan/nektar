// The files rail beside a chat (FilesRail.svelte): open or closed as the user left it, and shown
// while a chat with messages is on screen and no web page from a reply has the side panel. On a
// phone the same files open in a sheet instead (FilesSheet.svelte).
import { chatFiles } from './chat-files'
import { store } from './convs.svelte'
import { closePreview, preview } from './preview.svelte'
import { route } from './router.svelte'
import { settings } from './settings.svelte'
import { scrollToMessage } from './thread-window.svelte'
import { viewport } from './viewport.svelte'

/** The open chat's files, by message, oldest first. */
export const openChatFiles = () => chatFiles(store.cur?.messages ?? [])

/** How many files the open chat holds. */
export const openChatFileCount = () =>
  openChatFiles().reduce((n, group) => n + group.files.length, 0)

export const filesRailShown = () =>
  settings.filesRail &&
  route.view === 'chat' &&
  !!store.cur?.messages.length &&
  !preview.open &&
  !viewport.narrow

/** Opens the rail, in place of a web page in the side panel, or closes it. */
export function toggleFilesRail() {
  if (filesRailShown()) {
    settings.filesRail = false
    return
  }
  settings.filesRail = true
  closePreview()
}

/** Shows a file where its message in the open chat has it, or the message, and marks it for a
 * moment: the message is drawn first if it isn't (thread-window.svelte.ts). A picture or a
 * file's chip names its file's hash (stored-image.ts, the messages' chips). */
export async function goToFile(message: string, hash: string) {
  const at = await scrollToMessage(message, () => {
    const found = document.getElementById(`msg-${message}`)
    return found?.querySelector(`[data-attachment="${CSS.escape(hash)}"]`) ?? found
  })
  if (!at) return
  const accent = getComputedStyle(at).getPropertyValue('--accent')
  at.animate(
    [
      { outline: `2px solid ${accent}`, outlineOffset: '6px' },
      { outline: '2px solid transparent', outlineOffset: '6px' },
    ],
    { duration: 1600, easing: 'ease-out' },
  )
}
