// Shortcuts: a short name typed after / in the message box chooses a skill, or an item of the
// + menu, as choosing it in the menu does: `/web` turns web search on. The user gives a skill
// its shortcut in the skill library, and changes the + menu's in Settings, General. The server
// keeps them (store/aliases.rs), each skill's or item's own and none twice; a skill's export
// leaves its shortcut out.
import { readsImages, engine } from './engine.svelte'
import { RequestError } from './http'
import { nameWords, ranked } from './pickers'
import { getAliases, putAlias } from './store-api'
import { afterWrites } from './store-writes.svelte'
import { findSkill, isBuiltin, skillName, usableSkills } from './skills.svelte'

/** An item of the + menu a shortcut may choose, by the id the server keeps its shortcut under. */
export interface MenuItem {
  target: 'menu:web' | 'menu:image' | 'menu:document'
  name: string
  icon: string
}

/** The + menu's items that have shortcuts, as the menu lists them; each starts with one of its
 * own (`/web`, `/image`, `/doc`: migrations/015_aliases.sql). */
export const MENU_ITEMS: readonly MenuItem[] = [
  { target: 'menu:web', name: 'Web search', icon: 'search' },
  { target: 'menu:image', name: 'Attach an image', icon: 'image' },
  { target: 'menu:document', name: 'Attach a document', icon: 'file' },
]

/** What a shortcut chooses, as the picker lists it. */
export interface Choice {
  /** a + menu item's id, or a skill's */
  target: string
  name: string
  alias: string | null
  icon: string
}

/** Each shortcut, by the skill or item it chooses. */
export const aliases = $state<{ byTarget: Record<string, string> }>({ byTarget: {} })

export async function loadAliases() {
  aliases.byTarget = await getAliases()
}

export const aliasOf = (target: string): string | null => aliases.byTarget[target] ?? null

/** Whether the + menu offers the item now: an image only to a model that reads them, web search
 * only when something answers searches. */
function offered(item: MenuItem): boolean {
  if (item.target === 'menu:web') return engine.webOk
  if (item.target === 'menu:image') return readsImages()
  return true
}

/** What a / may choose now: the + menu's items it offers, then the skills it lists. */
export function choices(): Choice[] {
  const items = MENU_ITEMS.filter(offered).map((item) => ({
    ...item,
    alias: aliasOf(item.target),
  }))
  const skills = usableSkills().map((s) => ({
    target: s.id,
    name: skillName(s),
    alias: aliasOf(s.id),
    icon: 'spark2',
  }))
  return [...items, ...skills]
}

/** The choices that match what is typed after a `/`: by shortcut and by name, those a word
 * starts with it first. */
export const matchChoices = (all: readonly Choice[], query: string) =>
  ranked(all, query, (c) => [c.alias ?? '', ...nameWords(c.name)])

/** What a skill or item is called, for saying whose a shortcut is. */
function nameOf(target: string): string {
  const item = MENU_ITEMS.find((i) => i.target === target)
  if (item) return item.name
  const skill = findSkill(target)
  return skill ? skillName(skill) : 'another skill'
}

/** A shortcut as the server keeps it: in lower case, without the / it is typed after. */
export const normalizedAlias = (typed: string) => typed.trim().replace(/^\/+/, '').toLowerCase()

/** One word of up to 32 letters, digits, - and _, starting with a letter or a digit (as
 * `valid_alias` in store/aliases.rs). */
export const validAlias = (alias: string) => /^[a-z0-9][a-z0-9_-]{0,31}$/.test(alias)

/** Gives a skill or + menu item its shortcut, or with an empty one clears it: why it can't, when
 * it can't. */
export async function setAlias(target: string, typed: string): Promise<string | null> {
  const alias = normalizedAlias(typed)
  if (alias === (aliasOf(target) ?? '')) return null
  if (alias && !validAlias(alias))
    return 'A shortcut is one word of up to 32 letters, digits, - and _, starting with a letter or a digit.'
  const holder = Object.keys(aliases.byTarget).find(
    (other) => other !== target && aliases.byTarget[other] === alias,
  )
  if (alias && holder) return `/${alias} is the shortcut of ${nameOf(holder)} already.`
  try {
    // a skill just made is saved first
    if (!isBuiltin({ id: target }) && !target.startsWith('menu:'))
      await afterWrites(`skill:${target}`)
    await putAlias(target, alias || null)
  } catch (error) {
    const why = error instanceof RequestError ? error.message : String(error)
    return `Couldn’t save the shortcut. ${why}`
  }
  if (alias) aliases.byTarget[target] = alias
  else delete aliases.byTarget[target]
  return null
}

/** Forgets a deleted skill's shortcut: the server drops it with the skill. */
export function forgetAlias(target: string) {
  delete aliases.byTarget[target]
}
