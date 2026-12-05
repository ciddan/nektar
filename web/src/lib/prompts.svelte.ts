import { load, save } from './util'

export interface Prompt {
  id: string
  name: string
  text: string
  /** Last edit, in milliseconds since the epoch. */
  t: number
}

const KEY = 'nektar.prompts'
const LEGACY_ID = 'legacy-system-prompt'

export const prompts = $state({
  items: load<Prompt[]>(KEY) ?? [],
  saved: true,
})

export const findPrompt = (id: string | null | undefined) => prompts.items.find((p) => p.id === id)
export const promptName = (p: Prompt) => p.name.trim() || 'Untitled prompt'
export const promptPreview = (p: Prompt) => p.text.trim().split(/\r?\n/, 1)[0] || 'Empty prompt'

function persist() {
  prompts.saved = save(KEY, $state.snapshot(prompts.items))
}

export function migratePrompt(text: string): string {
  if (!findPrompt(LEGACY_ID)) {
    prompts.items.push({ id: LEGACY_ID, name: 'System prompt', text, t: Date.now() })
    persist()
  }
  return LEGACY_ID
}

export function createPrompt(copy?: Prompt): string {
  const id = crypto.getRandomValues(new Uint32Array(2)).join('-')
  prompts.items.unshift({
    id,
    name: copy ? promptName(copy) + ' (copy)' : 'Untitled prompt',
    text: copy?.text ?? '',
    t: Date.now(),
  })
  persist()
  return id
}

export function editPrompt(p: Prompt, field: 'name' | 'text', value: string) {
  p[field] = value
  p.t = Date.now()
  persist()
}

export function deletePrompt(id: string) {
  prompts.items = prompts.items.filter((p) => p.id !== id)
  persist()
}
