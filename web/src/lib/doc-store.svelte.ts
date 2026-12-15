// The documents the user keeps for the model to read (store/documents.rs): JSON objects, each
// filed under a type and a topic, with files. Every version saved is kept. The model searches
// and reads them while it answers; here the user writes and changes them.
//
// Unlike a skill, a document isn't saved as it's typed: the Documents view edits a copy, and
// Save makes a version of it. The copy is kept here, not in the view, so changes not saved yet
// wait while another page is shown; a reload asks first.
import type { StoredFile } from './convs.svelte'
import { blankLike, isObject, type JsonObject } from './json-doc'
import {
  getDocument,
  getDocuments,
  getDocumentVersions,
  importDocumentsZip,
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

/** The document the Documents view is to open, as a reply's step asks it to. */
export const documentsView = $state({ open: null as string | null })

/** The document open in the Documents view, as saved, and the copy of it being edited. */
export const editing = $state({
  saved: null as StoredDocument | null,
  draft: null as Draft | null,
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
  if (editing.saved?.id === id) editing.saved = editing.draft = null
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
