// The skills library: instructions for one kind of task each, which the model loads itself when a
// request fits one (see chat.svelte.ts), or which the user picks for a message.
import type { StoredFile } from './convs.svelte'
import { composer } from './drafts.svelte'
import { getSkills, putSkill, removeSkill, uploadOriginal } from './store-api'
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
  /** What it carries, in the order they were added. */
  files: SkillFile[]
}

/** A file a skill carries, of any kind. No type is kept: a tool that uses it checks it. */
export interface SkillFile extends StoredFile {
  /** What it is and how to use it: the model reads this with the skill. */
  description: string
}

/** What a skill may carry (store.rs, `SKILL_FILES` and the rest). */
export const MAX_SKILL_FILES = 10
export const MAX_SKILL_FILE = 16 << 20
export const MAX_SKILL_BYTES = 32 << 20
export const MAX_FILE_DESCRIPTION = 4000

/** A skill as a message keeps it: what the model was given, even if the skill changes later. */
export interface UsedSkill {
  name: string
  text: string
  /** the files it carried then, as the model was told of them, with what Nektar recognized each
   * as ("ComfyUI workflow for generate_image. Slots: …") */
  files?: (SkillFile & { what?: string })[]
  /** the user chose it, rather than the model */
  chosen?: boolean
}

export const skills = $state({
  items: [] as Skill[],
})

export async function loadSkills() {
  skills.items = (await getSkills()).map((s) => ({ ...s, files: s.files ?? [] }))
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
    files: copy ? $state.snapshot(copy.files) : [],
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

/** A control character, as Rust's `char::is_control` has them. */
function isControl(c: string): boolean {
  const code = c.codePointAt(0)!
  return code < 0x20 || (code >= 0x7f && code <= 0x9f)
}

/** A name the store takes for a skill's file (store.rs, `valid_file_name`). */
function validFileName(name: string): boolean {
  const chars = [...name]
  return (
    name !== '' &&
    chars.length <= 100 &&
    name.trim() === name &&
    !name.startsWith('.') &&
    !chars.some((c) => c === '/' || c === '\\' || isControl(c))
  )
}

/** Why a skill can't carry these files as well, or null when it can. */
function refusal(s: Skill, files: File[]): string | null {
  if (s.files.length + files.length > MAX_SKILL_FILES)
    return `A skill carries at most ${MAX_SKILL_FILES} files.`
  const names = s.files.map((f) => f.name.toLowerCase())
  let total = s.files.reduce((sum, f) => sum + f.size, 0)
  for (const file of files) {
    const name = file.name.toLowerCase()
    if (!validFileName(file.name))
      return `${file.name} can't be added: a name can't start with a dot or be longer than 100 characters.`
    if (names.includes(name)) return `The skill already has a file named ${file.name}.`
    names.push(name)
    if (file.size === 0) return `${file.name} is empty.`
    if (file.size > MAX_SKILL_FILE)
      return `${file.name} is too large (at most ${MAX_SKILL_FILE >> 20} MB).`
    total += file.size
  }
  if (total > MAX_SKILL_BYTES)
    return `A skill's files are at most ${MAX_SKILL_BYTES >> 20} MB together.`
  return null
}

/** Adds files to a skill, uploaded first: all of them, or none and the reason. */
export async function addSkillFiles(s: Skill, files: File[]): Promise<string | null> {
  const refused = refusal(s, files)
  if (refused) return refused
  try {
    const stored = await Promise.all(files.map(uploadOriginal))
    // checked again: another drop may have added files meanwhile
    const again = refusal(s, files)
    if (again) return again
    files.forEach((file, i) => s.files.push({ ...stored[i]!, name: file.name, description: '' }))
  } catch (error) {
    return `Couldn’t add the files. ${error instanceof Error ? error.message : ''}`.trim()
  }
  s.updated = Date.now()
  persist(s)
  return null
}

export function describeSkillFile(s: Skill, file: SkillFile, description: string) {
  file.description = description
  s.updated = Date.now()
  persist(s, 250)
}

export function removeSkillFile(s: Skill, name: string) {
  s.files = s.files.filter((f) => f.name !== name)
  s.updated = Date.now()
  persist(s)
}

export function deleteSkill(id: string) {
  skills.items = skills.items.filter((s) => s.id !== id)
  if (composer.draft.skill === id) composer.draft.skill = null
  queueWrite(
    `skill:${id}`,
    { label: 'the skill deletion', run: () => removeSkill(id) },
    { replace: true },
  )
}
