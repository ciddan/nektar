// A document's JSON as the Documents view edits and compares it (doc-store.svelte.ts): what kind
// each value is, a blank of the same shape, and the changes from one version to the next, by
// the path of each value that changed.

export type Json = string | number | boolean | null | Json[] | { [key: string]: Json }
export type JsonObject = { [key: string]: Json }

/** What a value is, as the editor shows it. */
export type Kind = 'text' | 'number' | 'yes/no' | 'list' | 'group' | 'empty'

export const KINDS: Kind[] = ['text', 'number', 'yes/no', 'list', 'group']

export function kindOf(value: Json): Kind {
  if (value === null) return 'empty'
  if (Array.isArray(value)) return 'list'
  if (typeof value === 'object') return 'group'
  if (typeof value === 'number') return 'number'
  if (typeof value === 'boolean') return 'yes/no'
  return 'text'
}

export const isObject = (value: Json): value is JsonObject =>
  value !== null && typeof value === 'object' && !Array.isArray(value)

/** A new value of a kind. */
export function blankOf(kind: Kind): Json {
  switch (kind) {
    case 'number':
      return 0
    case 'yes/no':
      return false
    case 'list':
      return []
    case 'group':
      return {}
    case 'empty':
      return null
    default:
      return ''
  }
}

/** A value of the same shape with nothing in it: a group keeps its keys, a list keeps its first
 * item's shape, once. A new document starts from another of its type this way. */
export function blankLike(value: Json): Json {
  if (Array.isArray(value)) return value.length ? [blankLike(value[0]!)] : []
  if (isObject(value))
    return Object.fromEntries(Object.entries(value).map(([key, v]) => [key, blankLike(v)]))
  return blankOf(kindOf(value))
}

/** A key's place in a path: `.look`, or `["two words"]` for one that isn't a plain name. */
export const keyPath = (key: string) =>
  /^[A-Za-z_][A-Za-z0-9_]*$/.test(key) ? '.' + key : `[${JSON.stringify(key)}]`

/** A change between two versions of a document: the path of the value, and what it was and is. */
export interface Change {
  path: string
  kind: 'added' | 'removed' | 'changed'
  before?: Json
  after?: Json
}

/** The changes from `before` to `after`, by path, in the order the keys come: a group or a list
 * is compared value by value, anything else as a whole. */
export function changes(before: Json, after: Json, path = '$'): Change[] {
  if (isObject(before) && isObject(after)) {
    const keys = [...new Set([...Object.keys(before), ...Object.keys(after)])]
    return keys.flatMap((key) => {
      const at = path + keyPath(key)
      if (!(key in after)) return [{ path: at, kind: 'removed' as const, before: before[key] }]
      if (!(key in before)) return [{ path: at, kind: 'added' as const, after: after[key] }]
      return changes(before[key]!, after[key]!, at)
    })
  }
  if (Array.isArray(before) && Array.isArray(after)) {
    const longest = Math.max(before.length, after.length)
    return Array.from({ length: longest }, (_, i) => {
      const at = `${path}[${i}]`
      if (i >= after.length) return [{ path: at, kind: 'removed' as const, before: before[i] }]
      if (i >= before.length) return [{ path: at, kind: 'added' as const, after: after[i] }]
      return changes(before[i]!, after[i]!, at)
    }).flat()
  }
  return JSON.stringify(before) === JSON.stringify(after)
    ? []
    : [{ path, kind: 'changed', before, after }]
}

/** A value in a line, for a change: text as it is, anything else as JSON, cut at `most`. */
export function shortText(value: Json | undefined, most = 160): string {
  const text = typeof value === 'string' ? value : JSON.stringify(value)
  return text.length > most ? text.slice(0, most - 1) + '…' : text
}

/** A document type as the store keeps it, from what was typed: lower case, words joined by _. */
export const typeFrom = (text: string) =>
  text
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9_]+/g, '_')
    .replace(/^_+|_+$/g, '')

/** Whether the store takes a document type (store/documents.rs, `valid_type`). */
export const validType = (type: string) => /^[a-z][a-z0-9_]{0,39}$/.test(type)

/** Whether the store takes a topic (store/documents.rs, `valid_topic`): a folder's name. */
/** A text's length in UTF-8, as the server and the sandbox's folder names count it. */
export const utf8Bytes = (text: string) => new TextEncoder().encode(text).length

export function validTopic(topic: string) {
  const chars = [...topic]
  return (
    topic !== '' &&
    chars.length <= 100 &&
    utf8Bytes(topic) <= 200 &&
    topic.trim() === topic &&
    !topic.startsWith('.') &&
    !chars.some((c) => c === '/' || c === '\\' || c.codePointAt(0)! < 0x20 || c === '\x7f')
  )
}
