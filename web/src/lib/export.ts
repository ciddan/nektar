// What the page has the browser save as a file: a conversation, as Markdown to read or JSON to keep
// or process; a stored file (the original of an attached file, or one code wrote); and a skill, or
// a type's documents, as a zip file with its files. All are the server's own downloads: the
// browser fetches them from their address, and the server names them (store_routes.rs).
import { whenSaved } from './convs.svelte'
import type { StoredFile } from './conv-types'
import {
  conversationExportPath,
  downloadPath,
  documentsExportPath,
  skillExportPath,
  type ExportFormat,
} from './store-api'
import { request } from './http'
import { afterWrites } from './store-writes.svelte'

/** Has the browser save what is at `path`, under the name the server gives it. */
function save(path: string) {
  const link = document.createElement('a')
  link.href = path
  // with it, an answer that isn't a file (one that has gone) never takes the page's place
  link.download = ''
  link.click()
}

/** Has the browser save the file the server makes at `path`. Throws with the server's reason when
 * it can't make it, as the browser's own download wouldn't tell the page. */
async function saveMade(path: string) {
  // the head says whether it can; a refusal's reason is in its body, so that is asked for whole
  await request(path, { method: 'HEAD' }).catch(() => request(path))
  save(path)
}

/** Saves a conversation's shown branch as a file. What the page has still to save of it goes
 * first, as the server writes the file from what it keeps. Throws when it can't. */
export async function exportConversation(
  conv: { id: string; promptId: string | null },
  format: ExportFormat,
) {
  await Promise.all([
    whenSaved(conv.id),
    // JSON names the model and has the system prompt
    afterWrites('settings'),
    ...(conv.promptId ? [afterWrites(`prompt:${conv.promptId}`)] : []),
  ])
  await saveMade(conversationExportPath(conv.id, format))
}

/** Saves a stored file as it was: an original kept of an attached file, or one code wrote. */
export function saveOriginal(file: StoredFile) {
  save(downloadPath(file.hash, file.name))
}

/** Saves a type's documents as one zip file: each one's JSON and the files it carries. */
export const exportDocuments = (type: string) => saveMade(documentsExportPath(type))

/** Saves a skill as one zip file: its fields and the files it carries. Its edits still being
 * saved go first, so the file holds what the editor shows. */
export async function exportSkill(id: string) {
  await afterWrites(`skill:${id}`)
  await saveMade(skillExportPath(id))
}
