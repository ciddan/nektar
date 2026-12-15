// The shape of the projects in the conversation list: a project can be inside another, at most
// DEPTH_MAX levels deep. The list holds every project in the user's order; a project's children
// are the ones that name it as their parent, in that same order. The server checks the same rules
// (store/projects.rs).

/** How many levels of projects there may be: a project, one inside it, and one inside that. */
export const DEPTH_MAX = 3

export interface TreeNode {
  id: string
  parentId?: string | null
}

/** The projects directly inside `parentId`, or at the top for null, in the list's order. */
export const childrenOf = <T extends TreeNode>(list: readonly T[], parentId: string | null): T[] =>
  list.filter((p) => (p.parentId ?? null) === parentId)

/** The project and those it is inside, nearest first; empty for one that isn't there. */
export function ancestry<T extends TreeNode>(list: readonly T[], id: string | null): T[] {
  const chain: T[] = []
  let next = id
  while (next) {
    const project = list.find((p) => p.id === next)
    // a loop can't happen, but a list read half-way through a change mustn't hang the page
    if (!project || chain.includes(project)) break
    chain.push(project)
    next = project.parentId ?? null
  }
  return chain
}

/** The projects from the top down to `id`, it last. */
export const pathOf = <T extends TreeNode>(list: readonly T[], id: string | null): T[] =>
  ancestry(list, id).toReversed()

/** How deep a project is: 1 at the top. */
export const depthOf = (list: readonly TreeNode[], id: string) => ancestry(list, id).length

/** The project and every project inside it, at any depth, it first. */
export function subtreeOf<T extends TreeNode>(list: readonly T[], id: string): T[] {
  const root = list.find((p) => p.id === id)
  if (!root) return []
  const found = [root]
  for (let i = 0; i < found.length; i++)
    for (const child of childrenOf(list, found[i]!.id))
      if (!found.includes(child)) found.push(child)
  return found
}

/** How many levels a project and what's inside it take: 1 for one with no projects inside. */
export function heightOf(list: readonly TreeNode[], id: string): number {
  const below = childrenOf(list, id).map((child) => heightOf(list, child.id))
  return 1 + Math.max(0, ...below)
}

/** Whether project `id` may go inside `parentId` (or to the top, for null): never inside itself
 * or anything inside it, and never deeper than DEPTH_MAX. */
export function canMoveInto(list: readonly TreeNode[], id: string, parentId: string | null) {
  if (!parentId) return true
  const above = ancestry(list, parentId)
  if (!above.length || above.some((p) => p.id === id)) return false
  return above.length + heightOf(list, id) <= DEPTH_MAX
}

/** Every project, parents before their children, siblings in the list's order: as the list shows
 * them all open, with how deep each is (0 at the top). */
export function treeOrder<T extends TreeNode>(list: readonly T[]): { project: T; depth: number }[] {
  const out: { project: T; depth: number }[] = []
  const walk = (parentId: string | null, depth: number) => {
    for (const project of childrenOf(list, parentId)) {
      out.push({ project, depth })
      if (depth < 16) walk(project.id, depth + 1)
    }
  }
  walk(null, 0)
  return out
}

/** Where a project dragged or moved lands: first inside a project, before or after one, or last
 * at the top. */
export type Place = { into: string } | { before: string } | { after: string } | { end: true }

/** A place as the list's drag names it: `into:<id>`, `before:<id>`, `after:<id>` or `end`. */
export function placeFrom(over: string | null): Place | null {
  if (over === 'end') return { end: true }
  const colon = over?.indexOf(':') ?? -1
  if (!over || colon < 0) return null
  const kind = over.slice(0, colon)
  const id = over.slice(colon + 1)
  if (!id) return null
  if (kind === 'into') return { into: id }
  if (kind === 'before') return { before: id }
  if (kind === 'after') return { after: id }
  return null
}

/** The parent a project put at `place` gets. */
export function parentAt(list: readonly TreeNode[], place: Place): string | null {
  if ('into' in place) return place.into
  if ('end' in place) return null
  const beside = list.find((p) => p.id === ('before' in place ? place.before : place.after))
  return beside?.parentId ?? null
}

/** The list with project `id` put at `place`, in its new order; the same list when it can't go
 * there. Positions aren't touched: the caller numbers them in the order answered. */
export function placed<T extends TreeNode>(list: readonly T[], id: string, place: Place): T[] {
  const moving = list.find((p) => p.id === id)
  const parentId = parentAt(list, place)
  if (!moving || !canMoveInto(list, id, parentId)) return [...list]
  if (('before' in place && place.before === id) || ('after' in place && place.after === id))
    return [...list]
  const rest = list.filter((p) => p !== moving)
  const moved = { ...moving, parentId } as T
  const siblings = childrenOf(rest, parentId)
  // the sibling it goes before, if any; else after the last one
  let before: T | undefined
  if ('into' in place) before = siblings[0]
  else if ('before' in place) before = siblings.find((p) => p.id === place.before)
  else if ('after' in place) before = siblings[siblings.findIndex((p) => p.id === place.after) + 1]
  if (before) {
    const at = rest.indexOf(before)
    return [...rest.slice(0, at), moved, ...rest.slice(at)]
  }
  const last = siblings.at(-1)
  const at = last ? rest.indexOf(last) + 1 : rest.length
  return [...rest.slice(0, at), moved, ...rest.slice(at)]
}

const counted = (n: number, one: string, many: string) => (n === 1 ? `1 ${one}` : `${n} ${many}`)

/** What's inside a project, said in words: "2 projects and 9 chats", "1 chat", "0 chats". */
export function inside(projects: number, chats: number): string {
  const parts = []
  if (projects) parts.push(counted(projects, 'project', 'projects'))
  if (chats || !projects) parts.push(counted(chats, 'chat', 'chats'))
  return parts.join(' and ')
}
