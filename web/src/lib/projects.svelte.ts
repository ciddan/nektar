// Projects: folders the user puts conversations in, kept by Nektar's server (store-api.ts). A
// conversation is in one project or in none (its `projectId`); a project can be inside another,
// at most three levels deep (project-tree.ts). Projects keep the order the user drags them into,
// among their siblings; deleting one deletes the projects inside it and puts their chats in the
// bin (bin.svelte.ts). Which are shown open is a setting.
import { chat } from './turn-state.svelte'
import {
  binConversations,
  moveConversation,
  PROJECTS_QUEUE,
  shownConversations,
  store,
} from './convs.svelte'
import type { ConvSummary } from './conv-types'
import {
  ancestry,
  canMoveInto,
  childrenOf,
  DEPTH_MAX,
  depthOf,
  pathOf,
  placed,
  subtreeOf,
  treeOrder,
  type Place,
} from './project-tree'
import { settings } from './settings.svelte'
import {
  getProjects,
  putProject,
  putProjectOrder,
  putProjectParent,
  removeProject,
} from './store-api'
import { queueWrite } from './store-writes.svelte'
import { latest } from './util'

export interface Project {
  id: string
  name: string
  /** the project it is inside, if any */
  parentId: string | null
  /** where it is among its siblings, lowest first: the server's, the page keeps `list` in order */
  position: number
  created: number
  /** how many conversations the server counts directly in it */
  count: number
}

export const projects = $state({
  /** in the user's order; a project's children are those naming it, in this same order */
  list: [] as Project[],
  /** the server's list has been read once */
  loaded: false,
  /** a project being named: inside `parentId`, or at the top; with `chat`, it goes in once made */
  naming: null as { parentId: string | null; chat: ConvSummary | null } | null,
})

const lists = latest()

/** Reads the list again; drops projects no longer there from the open ones. */
export async function loadProjects() {
  const newest = lists.next()
  try {
    const listed = await getProjects()
    if (!newest()) return
    projects.list = listed.map((p) => ({ ...p, parentId: p.parentId ?? null }))
    projects.loaded = true
  } catch {
    return // the list stays as it was; the next focus reads it again
  }
  const known = new Set(projects.list.map((p) => p.id))
  if (settings.openProjects.some((id) => !known.has(id)))
    settings.openProjects = settings.openProjects.filter((id) => known.has(id))
}

export const projectOf = (conv: ConvSummary | null | undefined): Project | undefined =>
  conv?.projectId ? projects.list.find((p) => p.id === conv.projectId) : undefined

/** The projects from the top down to the one a chat is in; empty for a loose chat. */
export const pathOfChat = (conv: ConvSummary | null | undefined): Project[] =>
  pathOf(projects.list, conv?.projectId ?? null)

/** A chat's projects as words: "Thesis / Chapter 1". */
export const pathName = (conv: ConvSummary | null | undefined) =>
  pathOfChat(conv)
    .map((p) => p.name)
    .join(' / ')

/** The projects directly inside `parentId`, or at the top for null, in the user's order. */
export const projectsIn = (parentId: string | null) => childrenOf(projects.list, parentId)

/** The projects inside one, at every depth, not counting it. */
export const projectsUnder = (id: string) => subtreeOf(projects.list, id).slice(1)

/** The conversations directly in a project, as the list shows them: by activity, newest first. */
export const chatsIn = (id: string): ConvSummary[] =>
  shownConversations().filter((c) => c.projectId === id)

/** The conversations in a project and in every project inside it. */
export function chatsUnder(id: string): ConvSummary[] {
  const ids = new Set(subtreeOf(projects.list, id).map((p) => p.id))
  return shownConversations().filter((c) => !!c.projectId && ids.has(c.projectId))
}

/** Whether a chat is in the project or in one inside it. */
export const isUnder = (conv: ConvSummary | null | undefined, id: string) =>
  ancestry(projects.list, conv?.projectId ?? null).some((p) => p.id === id)

export const depthOfProject = (id: string) => depthOf(projects.list, id)

/** Whether a project can have another made inside it: it isn't at the deepest level. */
export const roomInside = (id: string) => depthOfProject(id) < DEPTH_MAX

/** Whether project `id` may go inside `parentId`, or to the top for null. */
export const canMove = (id: string, parentId: string | null) =>
  canMoveInto(projects.list, id, parentId)

/** Every project as the Move to project menus list them: parents first, with their depth. */
export const projectTree = () => treeOrder(projects.list)

export const isOpen = (id: string) => settings.openProjects.includes(id)

export function setOpen(id: string, open: boolean) {
  if (open === isOpen(id)) return
  settings.openProjects = open
    ? [...settings.openProjects, id]
    : settings.openProjects.filter((p) => p !== id)
}

/** Opens a project and every project it is inside, so it shows. */
export function openPath(id: string | null) {
  for (const project of ancestry(projects.list, id)) setOpen(project.id, true)
}

/** A project's name as kept: trimmed, at most 200 characters, as the server keeps it. */
const nameOf = (name: string) => name.trim().slice(0, 200)

/** Makes a project, first inside `parentId` or at the top, open, and answers it; none for an
 * empty name or a parent at the deepest level. */
export function makeProject(name: string, parentId: string | null = null): Project | undefined {
  const kept = nameOf(name)
  if (!kept || (parentId && !roomInside(parentId))) return undefined
  const project: Project = {
    id: crypto.randomUUID(),
    name: kept,
    parentId,
    position: Math.min(0, ...projects.list.map((p) => p.position)) - 1,
    created: Date.now(),
    count: 0,
  }
  projects.list = [project, ...projects.list]
  openPath(project.id)
  queueWrite(PROJECTS_QUEUE, {
    label: 'the new project',
    run: () => putProject(project.id, kept, parentId),
  })
  return project
}

export function renameProject(id: string, name: string) {
  const kept = nameOf(name)
  const project = projects.list.find((p) => p.id === id)
  if (!project || !kept || kept === project.name) return
  project.name = kept
  queueWrite(PROJECTS_QUEUE, { label: 'the project’s name', run: () => putProject(id, kept) })
}

/** Puts the list in a new order, here and on the server, and moves a project to `parentId` when
 * that changed. */
function keep(list: Project[], moved?: { id: string; parentId: string | null }) {
  projects.list = list.map((p, i) => ({ ...p, position: i }))
  const ids = list.map((p) => p.id)
  if (moved)
    queueWrite(PROJECTS_QUEUE, {
      label: 'the project’s place',
      run: () => putProjectParent(moved.id, moved.parentId),
    })
  queueWrite(PROJECTS_QUEUE, { label: 'the projects’ order', run: () => putProjectOrder(ids) })
}

/** What moving a project changed, to take it back. */
export interface ProjectMove {
  id: string
  /** where it is now */
  to: string | null
  /** where it was, and the order then */
  from: string | null
  order: string[]
}

/** Puts project `id` at `place`: inside a project, before or after one, or last at the top. A
 * place it can't go, inside itself or too deep, does nothing. Answers the move when it went to
 * another parent, for the notice that offers Undo. */
export function placeProject(id: string, place: Place): ProjectMove | undefined {
  const project = projects.list.find((p) => p.id === id)
  if (!project) return undefined
  const order = projects.list.map((p) => p.id)
  const list = placed(projects.list, id, place)
  const moved = list.find((p) => p.id === id)!
  if (list.every((p, i) => p.id === order[i]) && moved.parentId === project.parentId)
    return undefined
  const from = project.parentId
  const to = moved.parentId
  keep(list, to === from ? undefined : { id, parentId: to })
  openPath(to)
  return to === from ? undefined : { id, to, from, order }
}

/** Takes a project move back: to its parent and the order before it. */
export function undoProjectMove(move: ProjectMove) {
  const byId = new Map(projects.list.map((p) => [p.id, p]))
  const restored = move.order.map((id) => byId.get(id)).filter((p): p is Project => !!p)
  // any made since go first, as they were
  const others = projects.list.filter((p) => !move.order.includes(p.id))
  const list = [...others, ...restored].map((p) =>
    p.id === move.id ? { ...p, parentId: move.from } : p,
  )
  if (!canMoveInto(list, move.id, move.from)) return
  keep(list, { id: move.id, parentId: move.from })
}

/** Puts a conversation in a project, which opens with those it is inside, or with null takes it
 * out. */
export function moveInto(conv: ConvSummary, projectId: string | null) {
  moveConversation(conv.id, projectId)
  openPath(projectId)
}

/** Deletes a project and every project inside it, and puts every conversation in any of them in
 * the bin: here at once, and then on the server. */
export function deleteProject(id: string) {
  const gone = new Set(subtreeOf(projects.list, id).map((p) => p.id))
  const chats = chatsUnder(id).map((c) => c.id)
  projects.list = projects.list.filter((p) => !gone.has(p.id))
  settings.openProjects = settings.openProjects.filter((p) => !gone.has(p))
  binConversations(chats, async () => {
    await removeProject(id)
    await loadProjects()
  })
}

/** Whether Nektar is answering in a chat in the project, or in one inside it: it can't be deleted
 * meanwhile. */
export const answeringIn = (id: string) => chat.busy && isUnder(store.answering, id)

/** What the list says after something is moved by a drag or a menu: where it went, with Undo. */
export interface MovedNotice {
  /** a chat moved, a project moved, or a chat put in the bin */
  kind: 'chat' | 'project' | 'bin'
  /** the project it went into, or null: the loose chats, the top of the projects, or the bin */
  to: string | null
  undo: () => void
}
