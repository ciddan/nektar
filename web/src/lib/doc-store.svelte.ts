// The documents the user keeps for the model to read (store/documents.rs): JSON objects, each
// filed under a type and a topic, with files. Every version saved is kept. The model searches
// and reads them while it answers; here the user writes and changes them.
//
// Unlike a skill, a document isn't saved as it's typed: the Documents view edits a copy, and
// Save makes a version of it. The copy is kept here, not in the view, so changes not saved yet
// wait while another page is shown; a reload asks first.
//
// The model proposes changes to them, and new ones (store/proposals.rs): a proposal changes
// nothing until the user approves it, as it is or as they edit it, here or on its card.
import type { StoredFile } from './convs.svelte'
import { blankLike, isObject, type JsonObject } from './json-doc'
import {
  getDocument,
  getDocuments,
  getDocumentVersions,
  getProposal,
  getProposals,
  importDocumentsZip,
  postApproval,
  postRejection,
  putDocument,
  removeDocument,
  restoreDocumentVersion,
} from './store-api'

/** A file a document carries, with what it is. */
export interface DocumentFile extends StoredFile {
  description: string
}

/** A document's version in use, as the store answers it. */
export interface StoredDocument {
  id: string
  document_type: string
  topic: string
  /** counted from 1 */
  version: number
  document: JsonObject
  files: DocumentFile[]
  created: number
  updated: number
}

/** A document as the list shows it. */
export interface DocumentSummary {
  id: string
  document_type: string
  topic: string
  /** other names its topic goes by (its `aliases`) */
  aliases: string[]
  version: number
  updated: number
  /** its keys at the top, in order */
  keys: string[]
  /** how many files it carries */
  files: number
}

/** A version saved, as its history shows it. */
export interface DocumentVersion {
  version: number
  saved: number
  document: JsonObject
  files: DocumentFile[]
}

/** What Save sends: the document as edited, and the version the edit began from. */
export interface DocumentEdit {
  document_type: string
  topic: string
  document: JsonObject
  files: DocumentFile[]
  /** none for a new document */
  base_version?: number
}

/** A document as it's being edited. */
export interface Draft {
  document_type: string
  topic: string
  document: JsonObject
  files: DocumentFile[]
}

/** Where a proposal is: waiting for the user, settled by them, or replaced by a later one of
 * the same document in the same chat. */
export type ProposalState = 'pending' | 'approved' | 'rejected' | 'superseded'

/** A change the model proposed to a document, or a new one: the document as it would be. */
export interface Proposal {
  id: string
  document_type: string
  topic: string
  /** the document it changes; none for a new one */
  document_id: string | null
  /** the version it was made from */
  base_version: number | null
  document: JsonObject
  /** every file the document would carry; none once it is settled */
  files: DocumentFile[]
  why: string
  conversation: string
  /** the reply that proposed it, and its step there */
  message: string
  step: number
  state: ProposalState
  /** approved: the version it made, and whether the user edited it first */
  version: number | null
  edited: boolean
  created: number
  settled: number | null
}

/** A proposal as its card draws it: with the version it was made from, and the version in use
 * now, which differ when the document changed since. */
export interface ProposalView extends Proposal {
  before: DocumentVersion | null
  current_version: number | null
}

/** What approving answers: the proposal settled, and the document as saved. */
export interface Approval {
  proposal: Proposal
  document: StoredDocument
}

/** What an import did. */
export interface DocumentsImport {
  document_type: string
  added: number
  updated: number
}

export const documents = $state({
  items: [] as DocumentSummary[],
  loaded: false,
  /** why the list couldn't be read */
  error: null as string | null,
})

/** The document the Documents view is to open, as a reply's step asks it to; or the proposal it
 * is to open to edit, then approve, as a proposal's card asks it to. */
export const documentsView = $state({
  open: null as string | null,
  edit: null as ProposalView | null,
})

/** The document open in the Documents view, as saved, and the copy of it being edited; or a
 * proposal being edited, to approve as edited, with the document as it is now (one with no
 * id and version 0 for a new document). */
export const editing = $state({
  saved: null as StoredDocument | null,
  draft: null as Draft | null,
  proposal: null as ProposalView | null,
})

/** The proposals that wait for the user, and those settled while the page is open, by id, for
 * every card of them to show it. */
export const proposals = $state({
  pending: [] as Proposal[],
  loaded: false,
  error: null as string | null,
  settled: {} as Record<string, Proposal>,
})

/** A copy of a saved document to edit: a snapshot, as the saved one may be state itself. */
export const draftOf = (document: StoredDocument): Draft =>
  $state.snapshot({
    document_type: document.document_type,
    topic: document.topic,
    document: document.document,
    files: document.files,
  })

/** Whether the document being edited has changes not saved. */
export function hasChanges(): boolean {
  if (!editing.saved || !editing.draft) return false
  return JSON.stringify($state.snapshot(editing.draft)) !== JSON.stringify(draftOf(editing.saved))
}

// closing the page or reloading it asks first while a document has changes not saved
if (typeof window !== 'undefined')
  window.addEventListener('beforeunload', (event) => {
    if (hasChanges()) event.preventDefault()
  })

const reason = (error: unknown) => (error instanceof Error ? error.message : String(error))

export async function loadDocuments() {
  try {
    documents.items = await getDocuments()
    documents.error = null
  } catch (error) {
    documents.error = `Couldn’t read the documents. ${reason(error)}`.trim()
  }
  documents.loaded = true
}

/** The types there are, in order, each with its documents by topic. */
export function documentsByType(items: DocumentSummary[]): [string, DocumentSummary[]][] {
  const types = new Map<string, DocumentSummary[]>()
  for (const item of items) {
    const of = types.get(item.document_type) ?? []
    of.push(item)
    types.set(item.document_type, of)
  }
  return [...types.entries()].toSorted(([a], [b]) => a.localeCompare(b))
}

/** Whether a document matches what was searched: its topic, its other names, its type or a
 * key at its top. */
export function documentMatches(item: DocumentSummary, query: string) {
  const needle = query.trim().toLowerCase()
  return [item.topic, item.document_type, ...item.aliases, ...item.keys].some((text) =>
    text.toLowerCase().includes(needle),
  )
}

/** Puts a document as saved in the list, in place of what it had. */
function listed(saved: StoredDocument) {
  const summary: DocumentSummary = {
    id: saved.id,
    document_type: saved.document_type,
    topic: saved.topic,
    aliases: aliasesOf(saved.document),
    version: saved.version,
    updated: saved.updated,
    keys: Object.keys(saved.document),
    files: saved.files.length,
  }
  const at = documents.items.findIndex((d) => d.id === saved.id)
  if (at >= 0) documents.items[at] = summary
  else documents.items.push(summary)
}

/** A document's `aliases`: a list of names, or one. */
function aliasesOf(document: JsonObject): string[] {
  const aliases = document.aliases
  if (typeof aliases === 'string') return [aliases]
  return Array.isArray(aliases) ? aliases.filter((a): a is string => typeof a === 'string') : []
}

export const readDocument = (id: string) => getDocument(id)

/** Saves an edit; the document as saved, or the reason it was refused (thrown). */
export async function saveDocument(id: string, edit: DocumentEdit): Promise<StoredDocument> {
  const saved = await putDocument(id, edit)
  listed(saved)
  return saved
}

/** Makes a new document of a type and topic: of the same shape, empty, as the type's latest
 * other document, when it has one. Its id, or the reason it was refused (thrown). */
export async function createDocument(type: string, topic: string): Promise<string> {
  const id = crypto.getRandomValues(new Uint32Array(2)).join('-')
  const latest = documents.items
    .filter((d) => d.document_type === type)
    .toSorted((a, b) => b.updated - a.updated)[0]
  let document: JsonObject = {}
  if (latest) {
    const shape = blankLike((await getDocument(latest.id)).document)
    if (isObject(shape)) document = shape
  }
  await saveDocument(id, { document_type: type, topic, document, files: [] })
  return id
}

export async function deleteDocument(id: string) {
  await removeDocument(id)
  documents.items = documents.items.filter((d) => d.id !== id)
  if (editing.saved?.id === id) closeEditor()
}

/** Closes what the Documents view edits. */
export function closeEditor() {
  editing.saved = editing.draft = editing.proposal = null
}

export const documentVersions = (id: string) => getDocumentVersions(id)

/** Brings back an earlier version as the newest: the document as it is then. */
export async function restoreVersion(id: string, version: number): Promise<StoredDocument> {
  const restored = await restoreDocumentVersion(id, version)
  listed(restored)
  return restored
}

/** Saves the documents of an exported zip file; what was added and updated. The list is read
 * again either way. */
export async function importDocuments(zip: File): Promise<DocumentsImport> {
  try {
    return await importDocumentsZip(zip)
  } finally {
    await loadDocuments()
  }
}

export async function loadProposals() {
  try {
    proposals.pending = await getProposals()
    proposals.error = null
  } catch (error) {
    proposals.error = `Couldn’t read the proposals. ${reason(error)}`.trim()
  }
  proposals.loaded = true
}

export const readProposal = (id: string) => getProposal(id)

/** Keeps a proposal as settled, for its cards, and out of the list that waits. */
function settled(proposal: Proposal) {
  proposals.settled[proposal.id] = proposal
  proposals.pending = proposals.pending.filter((p) => p.id !== proposal.id)
}

/** Approves a proposal, as it is or as `edited`: the document as saved, or the reason it was
 * refused (thrown), as a clash with a change made since. */
export async function approveProposal(
  id: string,
  edited: { document: JsonObject; files: DocumentFile[] } | null = null,
): Promise<StoredDocument> {
  const done = await postApproval(id, edited)
  settled(done.proposal)
  listed(done.document)
  return done.document
}

export async function rejectProposal(id: string) {
  settled(await postRejection(id))
}

/** Opens a proposal in the Documents view to edit, then approve: the document it would be, and
 * the document as it is now to compare it with. */
export async function editProposal(view: ProposalView) {
  const current = view.document_id ? await getDocument(view.document_id) : null
  editing.saved = current ?? {
    id: '',
    document_type: view.document_type,
    topic: view.topic,
    version: 0,
    document: {},
    files: [],
    created: 0,
    updated: 0,
  }
  editing.draft = $state.snapshot({
    document_type: view.document_type,
    topic: view.topic,
    document: view.document,
    files: view.files,
  })
  editing.proposal = view
}
