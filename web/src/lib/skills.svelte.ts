// The skills library: instructions for one kind of task each, which the model loads itself when a
// request fits one (see chat.svelte.ts), or which the user picks for a message.
import type { StoredFile } from './convs.svelte'
import { composer } from './drafts.svelte'
import { settings } from './settings.svelte'
import { validType } from './json-doc'
import { getSkills, importSkillZip, putSkill, removeSkill, uploadOriginal } from './store-api'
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
  /** The type of document it describes, as character_bible: with it loaded, the model may
   * propose documents of that type, for the user to approve. A type has one skill. */
  document_type?: string
  /** Only the user chooses it, for a message: the model isn't offered it. */
  manual?: boolean
}

/** A file a skill carries, of any kind. No type is kept: a tool that uses it checks it. */
export interface SkillFile extends StoredFile {
  /** What it is and how to use it: the model reads this with the skill. */
  description: string
}

/** What a skill may carry (store.rs, `SKILL_FILES` and the rest). */
export const MAX_SKILL_FILES = 10
const MAX_SKILL_FILE = 16 << 20
const MAX_SKILL_BYTES = 32 << 20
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

/** A skill that comes with Nektar (store/builtin_skills.rs): updated with it, and read-only. */
export const isBuiltin = (s: Pick<Skill, 'id'>) => s.id.startsWith('builtin-')

/** Whether the model may use the skill: one that comes with Nektar can be turned off. */
export const skillOn = (s: Pick<Skill, 'id'>) => !settings.skillsOff.includes(s.id)

export function turnSkill(s: Pick<Skill, 'id'>, on: boolean) {
  const others = settings.skillsOff.filter((id) => id !== s.id)
  settings.skillsOff = on ? others : [...others, s.id]
}

/** The skills the model can choose from: those with a name and instructions, and not turned off. */
export const usableSkills = () =>
  skills.items.filter((s) => s.name.trim() && s.text.trim() && skillOn(s))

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
    // a copy describes no documents: a type has one skill
    ...(copy?.manual ? { manual: true } : {}),
  }
  // after those that come with Nektar, which stay first
  skills.items.splice(skills.items.filter(isBuiltin).length, 0, skill)
  persist(skill)
  return id
}

/** Adds the skill in a zip file a skill's export made, as a new skill: the server saves it,
 * its files with it. Its id, or the reason it was refused (thrown). */
export async function importSkill(zip: File): Promise<string> {
  const skill = await importSkillZip(zip)
  skills.items.splice(skills.items.filter(isBuiltin).length, 0, {
    ...skill,
    files: skill.files ?? [],
  })
  return skill.id
}

export function editSkill(s: Skill, field: 'name' | 'description' | 'text', value: string) {
  s[field] = value
  s.updated = Date.now()
  persist(s, 250)
}

/** The skill, of the others, that describes documents of `type`: a type has one. */
export const describing = (type: string, other: Skill) =>
  skills.items.find((s) => s.id !== other.id && s.document_type === type)

/** Sets the type of document a skill describes, or none: why it can't, when it can't. */
export function setDocumentType(s: Skill, type: string): string | null {
  if (type && !validType(type))
    return 'A type is a short name: letters, digits and _, starting with a letter.'
  const taken = type ? describing(type, s) : undefined
  if (taken) return `${skillName(taken)} describes ${type} documents already: a type has one skill.`
  if (type) s.document_type = type
  else delete s.document_type
  s.updated = Date.now()
  persist(s)
  return null
}

/** Sets whether only the user chooses the skill. */
export function setManual(s: Skill, manual: boolean) {
  if (manual) s.manual = true
  else delete s.manual
  s.updated = Date.now()
  persist(s)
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
/** The skill's file named `name`, its case aside: the one a file of that name replaces. */
const fileNamed = (s: Skill, name: string) =>
  s.files.find((f) => f.name.toLowerCase() === name.toLowerCase())

/** Why `files` can't go into skill `s`, each under its own name or, with `as`, the one file under
 * that name; null when they can. A file of a name the skill has replaces that one. */
function refusal(s: Skill, files: File[], as?: string): string | null {
  const names: string[] = []
  let count = s.files.length
  let total = s.files.reduce((sum, f) => sum + f.size, 0)
  for (const file of files) {
    const name = as ?? file.name
    if (!validFileName(name))
      return `${name} can't be added: a name can't start with a dot or be longer than 100 characters.`
    if (names.includes(name.toLowerCase())) return `${name} is there twice.`
    names.push(name.toLowerCase())
    if (file.size === 0) return `${file.name} is empty.`
    if (file.size > MAX_SKILL_FILE)
      return `${file.name} is too large (at most ${MAX_SKILL_FILE >> 20} MB).`
    const replaced = fileNamed(s, name)
    if (replaced) total -= replaced.size
    else count++
    total += file.size
  }
  if (count > MAX_SKILL_FILES) return `A skill carries at most ${MAX_SKILL_FILES} files.`
  if (total > MAX_SKILL_BYTES)
    return `A skill's files are at most ${MAX_SKILL_BYTES >> 20} MB together.`
  return null
}

/** Adds files to a skill, uploaded first: all of them, or none and the reason. A file named as
 * one the skill has is its new version: it keeps that one's name and description. With `as`, the
 * one file is the new version of the skill's file of that name, whatever its own. */
export async function addSkillFiles(s: Skill, files: File[], as?: string): Promise<string | null> {
  const refused = refusal(s, files, as)
  if (refused) return refused
  try {
    const stored = await Promise.all(files.map(uploadOriginal))
    // checked again: another drop may have added files meanwhile
    const again = refusal(s, files, as)
    if (again) return again
    files.forEach((file, i) => {
      const { hash, mime, size } = stored[i]!
      const replaced = fileNamed(s, as ?? file.name)
      if (replaced) Object.assign(replaced, { hash, mime, size })
      else s.files.push({ hash, mime, size, name: file.name, description: '' })
    })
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
