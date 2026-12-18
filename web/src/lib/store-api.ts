import { RequestError, request } from './http'
import type { ConvSummary, Msg, Original, StoredConv } from './convs.svelte'
import type { Project } from './projects.svelte'
import type { Prompt } from './prompts.svelte'
import type { Skill } from './skills.svelte'
import type {
  Approval,
  DocumentEdit,
  DocumentSummary,
  DocumentVersion,
  DocumentsImport,
  Proposal,
  ProposalView,
  StoredDocument,
} from './doc-store.svelte'
import type { Settings } from './settings.svelte'
import type { BinnedChat, DiskUse, FileFilter, FilesPage } from './server-types'

const conversationPath = (id: string) => '/store/conversations/' + encodeURIComponent(id)
const promptPath = (id: string) => '/store/prompts/' + encodeURIComponent(id)
const projectPath = (id: string) => '/store/projects/' + encodeURIComponent(id)
const draftPath = (id: string) => '/store/drafts/' + encodeURIComponent(id)
const skillPath = (id: string) => '/store/skills/' + encodeURIComponent(id)
const documentPath = (id: string) => '/store/documents/' + encodeURIComponent(id)
const proposalPath = (id: string) => '/store/proposals/' + encodeURIComponent(id)
const messagePath = (id: string, message: string) =>
  conversationPath(id) + '/messages/' + encodeURIComponent(message)
const attachmentPath = (hash: string) => '/store/attachments/' + encodeURIComponent(hash)

async function write(path: string, method: 'POST' | 'PUT' | 'PATCH' | 'DELETE', value?: unknown) {
  const body = value === undefined ? undefined : JSON.stringify(value)
  await request(path, {
    method,
    body,
    headers: body === undefined ? undefined : { 'Content-Type': 'application/json' },
    keepalive: body === undefined || new Blob([body]).size < 60_000,
  })
}

export const getConversations = async (q = ''): Promise<ConvSummary[]> =>
  (await request('/store/conversations' + (q ? '?' + new URLSearchParams({ q }) : ''))).json()

export const getConversation = async (id: string): Promise<StoredConv> =>
  (await request(conversationPath(id))).json()

/** A page has shown the conversation: what happened in it meanwhile is read. */
export async function markRead(id: string) {
  await request(conversationPath(id) + '/read', { method: 'POST' })
}

export const putConversation = (conv: ConvSummary & { leaf?: string | null }) =>
  write(conversationPath(conv.id), 'PUT', conv)

export const putMessage = (id: string, message: Msg) =>
  write(messagePath(id, message.id), 'PUT', message)

export async function removeMessage(id: string, message: string) {
  await write(messagePath(id, message), 'DELETE')
  await forgetKept()
}

export const putReasoningOpen = (id: string, message: string, thinkOpen: boolean) =>
  write(messagePath(id, message), 'PATCH', { thinkOpen })

/** Deletes a conversation for good, from the bin or the list, with the files only it names. */
export async function removeConversation(id: string) {
  await write(conversationPath(id), 'DELETE')
  await forgetKept()
}

/** Puts a conversation in the bin: out of the list, with everything it has kept. */
export async function binConversation(id: string) {
  await request(conversationPath(id) + '/bin', { method: 'POST' })
}

/** Takes a conversation out of the bin, back into its project if that is still there. One
 * deleted for good meanwhile is gone: there is nothing to restore. */
export async function restoreConversation(id: string) {
  try {
    await request(conversationPath(id) + '/restore', { method: 'POST' })
  } catch (e) {
    if (!(e instanceof RequestError && e.status === 404)) throw e
  }
}

/** The chats in the bin, the latest binned first; those whose days are up have gone. */
export const getBin = async (): Promise<BinnedChat[]> => (await request('/store/bin')).json()

/** Deletes for good the chats `ids` the bin showed; one binned since stays. */
export async function emptyBin(ids: string[]) {
  await write('/store/bin/empty', 'POST', { ids })
  await forgetKept()
}

/** Puts a conversation in a project, or with null takes it out of the one it is in. */
export const putConversationProject = (id: string, project: string | null) =>
  write(conversationPath(id) + '/project', 'PUT', { project })

export const getProjects = async (): Promise<Project[]> => (await request('/store/projects')).json()

/** Makes a project, first among its siblings, inside `parent` or at the top; or renames one,
 * which stays where it is. */
export const putProject = (id: string, name: string, parent: string | null = null) =>
  write(projectPath(id), 'PUT', { name, parent })

/** Puts a project inside another, first among its children, or with null at the top. */
export const putProjectParent = (id: string, parent: string | null) =>
  write(projectPath(id) + '/parent', 'PUT', { parent })

export const putProjectOrder = (ids: string[]) => write('/store/projects/order', 'PUT', { ids })

/** Deletes a project and the projects inside it, and puts every conversation in any of them in
 * the bin. */
export async function removeProject(id: string) {
  await write(projectPath(id), 'DELETE')
  await forgetKept()
}

/** What the server copies into a new conversation, `into`: the branch to `leaf`, up to
 * `message` or from it on. A fork from a message starts with `summary`, when there is one. */
export interface Fork {
  into: string
  title: string
  message: string
  leaf: string | null
  mode: 'to' | 'from'
  summary?: string
}

export const postFork = async (id: string, fork: Fork): Promise<StoredConv> =>
  (
    await request(conversationPath(id) + '/fork', {
      method: 'POST',
      body: JSON.stringify(fork),
      headers: { 'Content-Type': 'application/json' },
    })
  ).json()

/** A draft as the server keeps it (drafts.svelte.ts): the documents that were read. */
export interface StoredDraft {
  text: string
  skill: string | null
  images: { name: string; hash: string; original?: Original }[]
  docs: {
    name: string
    text: string
    pages: number
    images: string[]
    note: string
    original?: Original
  }[]
}

/** The draft kept under `id`, or null when there is none. */
export async function getDraft(id: string): Promise<StoredDraft | null> {
  try {
    const response = await request(draftPath(id))
    const { text, skill, images, docs }: StoredDraft = await response.json()
    return { text, skill, images, docs }
  } catch (e) {
    if (e instanceof RequestError && e.status === 404) return null
    throw e
  }
}

export const putDraft = (id: string, draft: StoredDraft) => write(draftPath(id), 'PUT', draft)

export const removeDraft = (id: string) => write(draftPath(id), 'DELETE')

/** What a page of the Files list asks for (store/files.rs): the files `q` finds under `filter`,
 * newest first, from after `after`, at most `limit` (the server's 100 when not said). */
export interface FilesAsked {
  filter: FileFilter
  q: string
  after?: string | null
  limit?: number
}

/** A page of the files in the chats. */
export async function getFilesPage(asked: FilesAsked, signal?: AbortSignal): Promise<FilesPage> {
  const params = new URLSearchParams({ filter: asked.filter })
  if (asked.q) params.set('q', asked.q)
  if (asked.after) params.set('after', asked.after)
  if (asked.limit) params.set('limit', String(asked.limit))
  return (await request('/store/files?' + params.toString(), { signal })).json()
}

/** Deletes files from every chat they're in, and their bytes. */
export async function deleteStoredFiles(hashes: string[]) {
  await request('/store/files/delete', {
    method: 'POST',
    body: JSON.stringify({ hashes }),
    headers: { 'Content-Type': 'application/json' },
  })
}

export const getPrompts = async (): Promise<Prompt[]> => (await request('/store/prompts')).json()

export const putPrompt = (prompt: Prompt) => write(promptPath(prompt.id), 'PUT', prompt)

export const removePrompt = (id: string) => write(promptPath(id), 'DELETE')

export const getSkills = async (): Promise<Skill[]> => (await request('/store/skills')).json()

export const putSkill = (skill: Skill) => write(skillPath(skill.id), 'PUT', skill)

export const removeSkill = (id: string) => write(skillPath(id), 'DELETE')

/** Each shortcut typed after / in the message box, by the skill or + menu item it chooses. */
export const getAliases = async (): Promise<Record<string, string>> =>
  (await request('/store/aliases')).json()

/** Gives a skill or + menu item its shortcut, or with null clears it: refused (409) when another
 * has it. */
export const putAlias = (target: string, alias: string | null) =>
  write('/store/aliases/' + encodeURIComponent(target), 'PUT', { alias })

/** Another app, such as Loom, as Settings lists it: never its key, only the key's last four
 * characters (store/apps.rs). */
export interface ClientApp {
  id: string
  name: string
  keyHint: string
  created: number
  /** when a request last brought its key (ms), to the minute; null: never */
  lastUsed: number | null
  /** the ids of the skills offered to it */
  skills: string[]
}

/** An app with its key: the one time the key is sent. */
export interface ClientAppKey {
  app: ClientApp
  key: string
}

const appPath = (id: string) => '/store/apps/' + encodeURIComponent(id)

export const getApps = async (): Promise<ClientApp[]> => (await request('/store/apps')).json()

/** Makes an app: refused (409) when another has its name. */
export async function addApp(name: string): Promise<ClientAppKey> {
  const response = await request('/store/apps', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ name }),
  })
  return response.json()
}

export const renameApp = (id: string, name: string) => write(appPath(id), 'PUT', { name })

/** A new key for an app; the old one stops working. */
export async function renewAppKey(id: string): Promise<ClientAppKey> {
  const response = await request(appPath(id) + '/key', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: '{}',
  })
  return response.json()
}

export const removeApp = (id: string) => write(appPath(id), 'DELETE')

/** Offers a skill to these apps, by id, and to no others. */
export const putSkillApps = (skill: string, apps: string[]) =>
  write(skillPath(skill) + '/apps', 'PUT', { apps })

/** Saves the skill an exported zip file holds as a new skill, and answers it as saved. */
export async function importSkillZip(zip: Blob): Promise<Skill> {
  const response = await request('/store/skills', {
    method: 'POST',
    headers: { 'Content-Type': 'application/zip' },
    body: zip,
  })
  return response.json()
}

/** The file name a Content-Disposition header gives: its UTF-8 `filename*`, else `filename`. */
function attachmentName(disposition: string | null): string | null {
  const encoded = disposition?.match(/filename\*=UTF-8''([^;\s]+)/i)?.[1]
  if (encoded) {
    try {
      return decodeURIComponent(encoded)
    } catch {
      // not percent-encoded as it should be: the plain name follows
    }
  }
  return disposition?.match(/filename="([^"]+)"/i)?.[1] ?? null
}

/** A skill and its files as one zip file (`skill.json` and `files/`), and the name the server
 * gives it. */
export async function getSkillExport(id: string): Promise<{ name: string; zip: Blob }> {
  const response = await request(skillPath(id) + '/export')
  const name = attachmentName(response.headers.get('Content-Disposition')) ?? 'skill.zip'
  return { name, zip: await response.blob() }
}

/** Sends JSON, and answers the JSON the store answers. */
async function exchange<T>(path: string, method: 'PUT' | 'POST', value: unknown): Promise<T> {
  const response = await request(path, {
    method,
    body: JSON.stringify(value),
    headers: { 'Content-Type': 'application/json' },
  })
  return response.json()
}

export const getDocuments = async (): Promise<DocumentSummary[]> =>
  (await request('/store/documents')).json()

export const getDocument = async (id: string): Promise<StoredDocument> =>
  (await request(documentPath(id))).json()

/** Saves a document, new or edited: the document as saved, with the version it is now. */
export const putDocument = (id: string, edit: DocumentEdit) =>
  exchange<StoredDocument>(documentPath(id), 'PUT', edit)

export const removeDocument = (id: string) => write(documentPath(id), 'DELETE')

export const getDocumentVersions = async (id: string): Promise<DocumentVersion[]> =>
  (await request(documentPath(id) + '/versions')).json()

/** Brings back an earlier version of a document as its newest. */
export const restoreDocumentVersion = (id: string, version: number) =>
  exchange<StoredDocument>(documentPath(id) + '/restore', 'POST', { version })

/** A type's documents and their files as one zip file, and the name the server gives it. */
export async function getDocumentsExport(type: string): Promise<{ name: string; zip: Blob }> {
  const response = await request('/store/document-types/' + encodeURIComponent(type) + '/export')
  const name = attachmentName(response.headers.get('Content-Disposition')) ?? type + '.zip'
  return { name, zip: await response.blob() }
}

/** Saves the documents an exported zip file holds: what was added, and what updated. */
export async function importDocumentsZip(zip: Blob): Promise<DocumentsImport> {
  const response = await request('/store/documents', {
    method: 'POST',
    headers: { 'Content-Type': 'application/zip' },
    body: zip,
  })
  return response.json()
}

/** The model's proposals that wait for the user, oldest first. */
export const getProposals = async (): Promise<Proposal[]> =>
  (await request('/store/proposals')).json()

/** A proposal, with the version it was made from and the version in use now. */
export const getProposal = async (id: string): Promise<ProposalView> =>
  (await request(proposalPath(id))).json()

/** Approves a proposal, as it is or as the user edited it: it, settled, and the document saved. */
export const postApproval = (id: string, edited: { document: unknown; files: unknown } | null) =>
  exchange<Approval>(proposalPath(id) + '/approve', 'POST', edited ?? {})

/** Rejects a proposal: it, settled. */
export const postRejection = (id: string) =>
  exchange<Proposal>(proposalPath(id) + '/reject', 'POST', {})

export const getSettings = async (): Promise<Partial<Settings>> =>
  (await request('/store/settings')).json()

export const putSettings = (settings: Settings) => write('/store/settings', 'PUT', settings)

/** How much Nektar keeps on disk, and each chat: the folders as the server last measured them,
 * unless `again` asks it to measure them now. */
export const getDiskUse = async (again = false): Promise<DiskUse> =>
  (await request('/store/disk-use' + (again ? '?again=true' : ''))).json()

export async function uploadPicture(picture: Blob): Promise<string> {
  const response = await request('/store/attachments', {
    method: 'POST',
    headers: { 'Content-Type': picture.type },
    body: picture,
  })
  const { hash } = (await response.json()) as { hash: string }
  return hash
}

/** most an original may weigh (MAX_FILE in store_routes.rs) */
export const MAX_ORIGINAL = 100 << 20

/** Keeps a file as it is, of any type, for the sandbox and for saving again. */
export async function uploadOriginal(file: File): Promise<Original> {
  const mime = file.type || 'application/octet-stream'
  const response = await request('/store/files', {
    method: 'POST',
    headers: { 'Content-Type': mime },
    body: file,
  })
  const { hash } = (await response.json()) as { hash: string }
  return { hash, mime, size: file.size }
}

/** What Nektar recognizes in a stored file: a ComfyUI workflow's slots, or what's wrong with one
 * (store_routes.rs, `recognized`). Empty for a file it doesn't know. */
export interface Recognized {
  recognized?: string
  warning?: string
}

export const recognize = async (hash: string): Promise<Recognized> =>
  (await request(attachmentPath(hash) + '/recognized')).json()

/** Stored files the browser keeps: its HTTP cache won't keep one of megabytes, as ComfyUI's
 * pictures are, and Cache Storage keeps any size (on https or this machine, where it exists). A
 * file's address is its hash, so a kept one is never stale. */
const KEPT = 'nektar-files'
/** the most files kept; the oldest go first */
const MOST_KEPT = 200

async function keptFile(path: string, signal?: AbortSignal): Promise<Blob> {
  const cache = 'caches' in globalThis ? await caches.open(KEPT).catch(() => null) : null
  const kept = await cache?.match(path)
  if (kept) return kept.blob()
  const response = await request(path, { signal })
  if (cache) void keep(cache, path, response.clone())
  return response.blob()
}

async function keep(cache: Cache, path: string, response: Response) {
  try {
    await cache.put(path, response)
    const keys = await cache.keys()
    for (const old of keys.slice(0, Math.max(0, keys.length - MOST_KEPT))) await cache.delete(old)
  } catch {
    // a full or closed store: the file is fetched again next time
  }
}

/** Forgets the files kept, as a conversation or a message goes: what is still shown is fetched
 * again, and a deleted picture doesn't stay in the browser. */
async function forgetKept() {
  if ('caches' in globalThis) await caches.delete(KEPT).catch(() => false)
}

/** A stored file as it is: a picture to enlarge or save. */
export const getPicture = (hash: string, signal?: AbortSignal): Promise<Blob> =>
  keptFile(attachmentPath(hash), signal)

/** A stored picture as a tile of the Files page shows it: a JPEG 480 pixels on its shorter side,
 * or the picture itself when it is as small (store_routes.rs, `thumbnail`). Not kept with the
 * files above, which thousands of tiles would push out: the browser's own cache keeps it. */
export const getThumbnail = async (hash: string, signal?: AbortSignal): Promise<Blob> =>
  (await request(attachmentPath(hash) + '/thumb', { signal })).blob()

/** A stored picture as a reply shows it: a JPEG at most 1280 pixels wide, or the picture itself
 * when it is small already (store_routes.rs, `preview`). */
export const getPreview = (hash: string, signal?: AbortSignal): Promise<Blob> =>
  keptFile(attachmentPath(hash) + '/preview', signal)
