// A conversation exported as JSON (the server's store/conversation_export.rs), read back in as a
// new conversation: its pictures go to the store again, and its system prompt is the one kept here
// with the same text, or a new one made from it, and its reasoning level comes along when it has
// one. A reply's steps, sources and skills come back as they were; the files named on a message
// don't, as the export doesn't hold them.
import type { Conv, Doc, Msg } from './conv-types'
import type { Step } from './server-types'
import type { Source } from './markdown'
import type { UsedSkill } from './skills.svelte'
import { addPrompt, prompts } from './prompts.svelte'
import { reasoningFrom } from './reasoning'
import { uploadPicture } from './store-api'

/** A document as an export from before documents kept their text names it: the model is told so. */
const NO_TEXT = '(The document’s text was not in the exported file.)'

export class ImportError extends Error {}

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value)

const text = (value: unknown): string | undefined => (typeof value === 'string' ? value : undefined)

/** A picture from its data URL, as an export has it. */
function pictureFrom(url: unknown): Blob {
  const match = typeof url === 'string' && /^data:([^;,]+);base64,(.*)$/s.exec(url)
  if (!match) throw new ImportError('A picture in the file isn’t one Nektar can read.')
  const bytes = Uint8Array.from(atob(match[2]!), (c) => c.charCodeAt(0))
  return new Blob([bytes], { type: match[1] })
}

/** A document: its name alone, or its name and text. */
function docFrom(value: unknown): Doc | null {
  if (typeof value === 'string') return { name: value, text: NO_TEXT }
  if (!isRecord(value) || typeof value.name !== 'string') return null
  const pages = typeof value.pages === 'number' && value.pages > 0 ? value.pages : undefined
  return { name: value.name, text: text(value.text) ?? NO_TEXT, ...(pages ? { pages } : {}) }
}

/** A reply's records of one kind: those `valid` accepts, as they are. */
function records<T>(value: unknown, valid: (r: Record<string, unknown>) => boolean): T[] {
  return Array.isArray(value) ? (value.filter((r) => isRecord(r) && valid(r)) as T[]) : []
}

/** What a step of each kind must have for the page to draw it. The kinds are the server's: a new
 * one is a type error here until it says. */
const STEPS: Record<Step['kind'], (s: Record<string, unknown>) => boolean> = {
  run: (s) => typeof s.code === 'string',
  clone: (s) => typeof s.url === 'string' && typeof s.repo === 'string',
  install: (s) => typeof s.manifest === 'string' || Array.isArray(s.packages),
  download: (s) => typeof s.url === 'string',
  view: (s) => typeof s.path === 'string',
  document: (s) => s.action === 'find' || s.action === 'read',
  proposal: (s) => typeof s.document_type === 'string' && typeof s.topic === 'string',
  memory: (s) => ['add', 'update', 'forget', 'read', 'find'].includes(String(s.did)),
  training: (s) =>
    ['train', 'status', 'stop', 'save', 'samples'].includes(String(s.action)) &&
    Array.isArray(s.jobs) &&
    isRecord(s.overrides),
  map: (s) => Array.isArray(s.asked) && Array.isArray(s.places) && Array.isArray(s.missing),
  search: (s) => Array.isArray(s.results),
  open: (s) => Array.isArray(s.results),
  imagesearch: (s) => typeof s.q === 'string' && Array.isArray(s.pictures),
  unread: (s) => typeof s.tool === 'string' && typeof s.chars === 'number',
  compact: (s) => ['cleared', 'shortened', 'summarized', 'noted'].includes(String(s.how)),
  read: (s) => typeof s.file === 'string' && typeof s.skill === 'string',
  image: (s) => typeof s.file === 'string' && typeof s.skill === 'string',
}
const isKind = (kind: unknown): kind is Step['kind'] =>
  typeof kind === 'string' && Object.hasOwn(STEPS, kind)
const isStep = (s: Record<string, unknown>) => isKind(s.kind) && STEPS[s.kind](s)
const isSource = (s: Record<string, unknown>) => typeof s.url === 'string'
const isSkill = (s: Record<string, unknown>) =>
  typeof s.name === 'string' && typeof s.text === 'string'

/** The messages of the file, checked, each following the one before, with their pictures still
 * as data URLs. */
function messagesFrom(value: unknown): { msg: Msg; pictures: unknown[] }[] {
  if (!Array.isArray(value) || !value.length)
    throw new ImportError('The file has no messages to import.')
  const now = Date.now()
  let parent: string | null = null
  return value.map((m, i) => {
    const content = isRecord(m) ? text(m.content) : undefined
    if (!isRecord(m) || (m.role !== 'user' && m.role !== 'assistant') || content === undefined)
      throw new ImportError('The file has a message Nektar can’t read.')
    const reasoning = text(m.reasoning)
    const docs = Array.isArray(m.documents)
      ? m.documents.map(docFrom).filter((d): d is Doc => d !== null)
      : []
    const reply = m.role === 'assistant'
    const steps = reply ? records<Step>(m.steps, isStep) : []
    const sources = reply ? records<Source>(m.sources, isSource) : []
    const skills = reply ? records<UsedSkill>(m.skills, isSkill) : []
    const msg: Msg = {
      id: crypto.randomUUID(),
      parent,
      created: now + i,
      role: m.role,
      content,
      ...(reasoning ? { reasoning } : {}),
      ...(docs.length ? { docs } : {}),
      ...(steps.length ? { steps } : {}),
      ...(sources.length ? { sources } : {}),
      ...(skills.length ? { skills } : {}),
    }
    parent = msg.id
    return { msg, pictures: Array.isArray(m.images) ? m.images : [] }
  })
}

/** The id of the kept prompt with the file's prompt text, made if there is none. */
function promptFrom(value: unknown): string | null {
  if (!isRecord(value)) return null
  const promptText = text(value.text)
  if (!promptText?.trim()) return null
  const same = prompts.items.find((p) => p.text.trim() === promptText.trim())
  return same?.id ?? addPrompt(text(value.name) ?? '', promptText)
}

/** Reads an exported conversation and makes a new one from it, to be saved with saveTurn. */
export async function importJson(file: File): Promise<Conv> {
  let body: unknown
  try {
    body = JSON.parse(await file.text())
  } catch {
    throw new ImportError('The file isn’t JSON.')
  }
  if (!isRecord(body)) throw new ImportError('The file isn’t an exported conversation.')

  const read = messagesFrom(body.messages)
  // the pictures first: the conversation is only made once they are all in the store
  const messages = await Promise.all(
    read.map(async ({ msg, pictures }) => {
      if (!pictures.length) return msg
      const blobs = pictures.map(pictureFrom)
      return { ...msg, images: await Promise.all(blobs.map(uploadPicture)) }
    }),
  )
  const now = Date.now()
  return {
    id: crypto.randomUUID(),
    title: text(body.title)?.trim() || file.name.replace(/\.json$/i, '') || 'Imported chat',
    created: now,
    updated: now,
    promptId: promptFrom(body.systemPrompt),
    reasoning: reasoningFrom(body.reasoning) ?? null,
    messages,
    branches: [],
  }
}
