import { PAGE, errorText } from './api'
import type { ConvSummary, Msg, Original, StoredConv } from './convs.svelte'
import type { Prompt } from './prompts.svelte'
import type { Skill } from './skills.svelte'
import type { Settings } from './settings.svelte'

export const conversationPath = (id: string) => '/store/conversations/' + encodeURIComponent(id)
const promptPath = (id: string) => '/store/prompts/' + encodeURIComponent(id)
const draftPath = (id: string) => '/store/drafts/' + encodeURIComponent(id)
const skillPath = (id: string) => '/store/skills/' + encodeURIComponent(id)
const messagePath = (id: string, message: string) =>
  conversationPath(id) + '/messages/' + encodeURIComponent(message)
export const attachmentPath = (hash: string) => '/store/attachments/' + encodeURIComponent(hash)

async function request(path: string, init?: RequestInit): Promise<Response> {
  const response = await fetch(path, { ...init, headers: { ...PAGE, ...init?.headers } })
  if (!response.ok) throw new Error(await errorText(response))
  return response
}

async function write(path: string, method: 'PUT' | 'PATCH' | 'DELETE', value?: unknown) {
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

export const putConversation = (conv: ConvSummary & { leaf?: string | null }) =>
  write(conversationPath(conv.id), 'PUT', conv)

export const putMessage = (id: string, message: Msg) =>
  write(messagePath(id, message.id), 'PUT', message)

export const removeMessage = (id: string, message: string) =>
  write(messagePath(id, message), 'DELETE')

export const putReasoningOpen = (id: string, message: string, thinkOpen: boolean) =>
  write(messagePath(id, message), 'PATCH', { thinkOpen })

export const removeConversation = (id: string) => write(conversationPath(id), 'DELETE')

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
  const response = await fetch(draftPath(id), { headers: PAGE })
  if (response.status === 404) return null
  if (!response.ok) throw new Error(await errorText(response))
  const { text, skill, images, docs }: StoredDraft = await response.json()
  return { text, skill, images, docs }
}

export const putDraft = (id: string, draft: StoredDraft) => write(draftPath(id), 'PUT', draft)

export const removeDraft = (id: string) => write(draftPath(id), 'DELETE')

export const getPrompts = async (): Promise<Prompt[]> => (await request('/store/prompts')).json()

export const putPrompt = (prompt: Prompt) => write(promptPath(prompt.id), 'PUT', prompt)

export const removePrompt = (id: string) => write(promptPath(id), 'DELETE')

export const getSkills = async (): Promise<Skill[]> => (await request('/store/skills')).json()

export const putSkill = (skill: Skill) => write(skillPath(skill.id), 'PUT', skill)

export const removeSkill = (id: string) => write(skillPath(id), 'DELETE')

export const getSettings = async (): Promise<Partial<Settings>> =>
  (await request('/store/settings')).json()

export const putSettings = (settings: Settings) => write('/store/settings', 'PUT', settings)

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

export const getPicture = async (hash: string, signal?: AbortSignal): Promise<Blob> =>
  (await request(attachmentPath(hash), { signal })).blob()
