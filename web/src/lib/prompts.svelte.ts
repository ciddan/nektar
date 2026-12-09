import { getPrompts, putPrompt, removePrompt } from './store-api'
import { queueWrite } from './store-writes.svelte'

export interface Prompt {
  id: string
  name: string
  text: string
  /** Last edit, in milliseconds since the epoch. */
  updated: number
}

export const prompts = $state({ items: [] as Prompt[] })

export async function loadPrompts() {
  prompts.items = await getPrompts()
}

export const findPrompt = (id: string | null | undefined) => prompts.items.find((p) => p.id === id)
export const promptName = (p: Prompt) => p.name.trim() || 'Untitled prompt'
export const promptPreview = (p: Prompt) => p.text.trim().split(/\r?\n/, 1)[0] || 'Empty prompt'

function persist(prompt: Prompt, delay = 0) {
  const snapshot = $state.snapshot(prompt)
  queueWrite(
    `prompt:${snapshot.id}`,
    { label: 'the prompt', run: () => putPrompt(snapshot) },
    {
      delay,
      replace: true,
    },
  )
}

export function createPrompt(copy?: Prompt): string {
  const id = crypto.getRandomValues(new Uint32Array(2)).join('-')
  const prompt = {
    id,
    name: copy ? promptName(copy) + ' (copy)' : 'Untitled prompt',
    text: copy?.text ?? '',
    updated: Date.now(),
  }
  prompts.items.unshift(prompt)
  persist(prompt)
  return id
}

/** Keeps a prompt that came with an imported conversation. */
export function addPrompt(name: string, text: string): string {
  const id = crypto.getRandomValues(new Uint32Array(2)).join('-')
  const prompt = { id, name: name.trim() || 'Imported prompt', text, updated: Date.now() }
  prompts.items.unshift(prompt)
  persist(prompt)
  return id
}

export function editPrompt(p: Prompt, field: 'name' | 'text', value: string) {
  p[field] = value
  p.updated = Date.now()
  persist(p, 250)
}

export function deletePrompt(id: string) {
  prompts.items = prompts.items.filter((p) => p.id !== id)
  queueWrite(
    `prompt:${id}`,
    { label: 'the prompt deletion', run: () => removePrompt(id) },
    { replace: true },
  )
}
