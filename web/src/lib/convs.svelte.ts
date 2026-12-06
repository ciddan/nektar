// Conversations, kept in this browser.
import type { Source } from './markdown'
import { findPrompt } from './prompts.svelte'
import { legacyPromptId, settings } from './settings.svelte'
import { load, save } from './util'

export interface Stats {
  /** prompt tokens, from FLM's usage */
  prompt?: number
  /** of which FLM's prefix cache already had */
  cached?: number
  /** tokens written; an estimate (approx) when the reply stopped before FLM's usage came */
  out?: number | null
  approx?: boolean
  /** seconds to the first token, a model load included */
  ttft?: number | null
  /** seconds nektar waited for the model to load, before the prompt was read */
  load?: number | null
  /** prompt tokens read per second, and tokens written per second */
  pps?: number | null
  tps?: number | null
}

export interface WebStep {
  kind: 'search' | 'open'
  q: string
  url: string
  title?: string
  state: 'run' | 'ok' | 'err'
  err?: string
  results: number[]
}

export interface Doc {
  name: string
  pages?: number
  text: string
}

export interface Msg {
  role: 'user' | 'assistant'
  content: string
  reasoning?: string
  images?: string[]
  docs?: Doc[]
  /** stop, length, aborted (stopped by the user), incomplete (the stream ended early), error */
  finish?: string
  error?: string
  stats?: Stats
  /** the Reasoning block open or closed, as the user left it */
  thinkOpen?: boolean
  steps?: WebStep[]
  sources?: Source[]
}

export interface Conv {
  id: string
  title: string
  t: number
  messages: Msg[]
  promptId?: string | null
}

const KEY = 'nektar.convs'
const MAX = 100
const convs = load<Conv[]>(KEY) ?? []

// Older chats used the global prompt. Give them its migrated ID before saving the new settings.
if (legacyPromptId && convs.some((c) => c.promptId === undefined)) {
  for (const c of convs) {
    if (c.promptId === undefined) c.promptId = legacyPromptId
  }
  save(KEY, convs)
}

export const store = $state({
  convs,
  cur: null as Conv | null,
})

/** Saves the conversations; when the browser's storage is full, the oldest are dropped. */
export function saveConvs() {
  let list = $state.snapshot(store.convs).slice(0, MAX)
  while (list.length && !save(KEY, list)) list = list.slice(0, Math.floor(list.length * 0.7))
}

export function newConv(): Conv {
  store.cur = {
    id: Date.now().toString(36) + Math.random().toString(36).slice(2, 6),
    title: 'New chat',
    t: Date.now(),
    messages: [],
    promptId: findPrompt(settings.promptId)?.id ?? null,
  }
  return store.cur
}

export function choosePrompt(id: string | null) {
  if (!store.cur) return
  store.cur.promptId = id
  settings.promptId = id
  if (store.convs.includes(store.cur)) saveConvs()
}

export function openConv(id: string) {
  const c = store.convs.find((x) => x.id === id)
  if (c) store.cur = c
}

export function deleteConv(id: string) {
  store.convs = store.convs.filter((c) => c.id !== id)
  saveConvs()
  if (store.cur?.id === id) newConv()
}

/** Keeps the current conversation, titled after its first message, at the top of the list. */
export function keepCur(firstText: string) {
  const c = store.cur
  if (!c || store.convs.includes(c)) return
  c.title = firstText.length > 42 ? firstText.slice(0, 40) + '...' : firstText || 'New chat'
  c.t = Date.now()
  store.convs.unshift(c)
}
