// The skills library: instructions for one kind of task each, which the model loads itself when a
// request fits one (see chat.svelte.ts), or which the user picks for a message.
import { getSkills, putSkill, removeSkill } from './store-api'
import { queueWrite } from './store-writes.svelte'

export interface Skill {
  id: string
  name: string
  /** When to use it: the model reads this for every request, to choose. */
  description: string
  /** What to do: the model reads this once it has chosen the skill. */
  text: string
  /** Last edit, in milliseconds since the epoch. */
  updated: number
}

/** A skill as a message keeps it: what the model was given, even if the skill changes later. */
export interface UsedSkill {
  name: string
  text: string
  /** the user chose it, rather than the model */
  chosen?: boolean
}

export const skills = $state({
  items: [] as Skill[],
  /** the skill the user chose for the next message; null: the model chooses */
  next: null as string | null,
})

export async function loadSkills() {
  skills.items = await getSkills()
}

export const findSkill = (id: string | null | undefined) => skills.items.find((s) => s.id === id)
export const skillName = (s: Pick<Skill, 'name'>) => s.name.trim() || 'Untitled skill'
export const skillPreview = (s: Skill) =>
  s.description.trim().split(/\r?\n/, 1)[0] || 'No description yet'

/** The skills the model can choose from: those with a name and instructions. */
export const usableSkills = () => skills.items.filter((s) => s.name.trim() && s.text.trim())

function persist(skill: Skill, delay = 0) {
  const snapshot = $state.snapshot(skill)
  queueWrite(
    `skill:${snapshot.id}`,
    { label: 'the skill', run: () => putSkill(snapshot) },
    { delay, replace: true },
  )
}

export function createSkill(copy?: Skill): string {
  const id = crypto.getRandomValues(new Uint32Array(2)).join('-')
  const skill = {
    id,
    name: copy ? skillName(copy) + ' (copy)' : 'Untitled skill',
    description: copy?.description ?? '',
    text: copy?.text ?? '',
    updated: Date.now(),
  }
  skills.items.unshift(skill)
  persist(skill)
  return id
}

export function editSkill(s: Skill, field: 'name' | 'description' | 'text', value: string) {
  s[field] = value
  s.updated = Date.now()
  persist(s, 250)
}

export function deleteSkill(id: string) {
  skills.items = skills.items.filter((s) => s.id !== id)
  if (skills.next === id) skills.next = null
  queueWrite(
    `skill:${id}`,
    { label: 'the skill deletion', run: () => removeSkill(id) },
    { replace: true },
  )
}
