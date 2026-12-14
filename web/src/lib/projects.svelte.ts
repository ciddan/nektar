// Projects: folders the user puts conversations in, kept by Nektar's server (store-api.ts). A
// conversation is in one project or in none (its `projectId`); projects keep the order the user
// drags them into, and deleting one deletes its conversations. Which are shown open is a setting.
import { chat } from './chat.svelte'
import {
  deleteConversations,
  moveConversation,
  PROJECTS_QUEUE,
  shownConversations,
  store,
  type ConvSummary,
} from './convs.svelte'
import { settings } from './settings.svelte'
import { getProjects, putProject, putProjectOrder, removeProject } from './store-api'
import { queueWrite } from './store-writes.svelte'

export interface Project {
  id: string
  name: string
  /** where it is in the list, lowest first: the server's, the page keeps `list` in order */
  position: number
  created: number
  /** how many conversations the server counts in it */
  count: number
}

export const projects = $state({
  /** in the user's order */
  list: [] as Project[],
  /** the server's list has been read once */
  loaded: false,
})

/** Reads the list again; drops projects no longer there from the open ones. */
export async function loadProjects() {
  try {
    projects.list = await getProjects()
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

/** The conversations in a project, as the list shows them: by activity, newest first. */
export const chatsIn = (id: string): ConvSummary[] =>
  shownConversations().filter((c) => c.projectId === id)

export const isOpen = (id: string) => settings.openProjects.includes(id)

export function setOpen(id: string, open: boolean) {
  if (open === isOpen(id)) return
  settings.openProjects = open
    ? [...settings.openProjects, id]
    : settings.openProjects.filter((p) => p !== id)
}

/** A project's name as kept: trimmed, at most 200 characters, as the server keeps it. */
const nameOf = (name: string) => name.trim().slice(0, 200)

/** Makes a project at the top of the list, open, and answers it; none for an empty name. */
export function makeProject(name: string): Project | undefined {
  const kept = nameOf(name)
  if (!kept) return undefined
  const project: Project = {
    id: crypto.randomUUID(),
    name: kept,
    position: Math.min(0, ...projects.list.map((p) => p.position)) - 1,
    created: Date.now(),
    count: 0,
  }
  projects.list = [project, ...projects.list]
  setOpen(project.id, true)
  queueWrite(PROJECTS_QUEUE, { label: 'the new project', run: () => putProject(project.id, kept) })
  return project
}

export function renameProject(id: string, name: string) {
  const kept = nameOf(name)
  const project = projects.list.find((p) => p.id === id)
  if (!project || !kept || kept === project.name) return
  project.name = kept
  queueWrite(PROJECTS_QUEUE, { label: 'the project’s name', run: () => putProject(id, kept) })
}

/** Moves project `id` to `index` in the list, and keeps the order. */
export function moveProject(id: string, index: number) {
  const from = projects.list.findIndex((p) => p.id === id)
  if (from < 0) return
  const list = projects.list.toSpliced(from, 1)
  const to = Math.max(0, Math.min(index > from ? index - 1 : index, list.length))
  if (to === from) return
  list.splice(to, 0, projects.list[from]!)
  projects.list = list.map((p, i) => ({ ...p, position: i }))
  const ids = list.map((p) => p.id)
  queueWrite(PROJECTS_QUEUE, { label: 'the projects’ order', run: () => putProjectOrder(ids) })
}

/** Puts a conversation in a project, which opens, or with null takes it out. */
export function moveInto(conv: ConvSummary, projectId: string | null) {
  moveConversation(conv.id, projectId)
  if (projectId) setOpen(projectId, true)
}

/** Deletes a project and every conversation in it, here at once and then on the server. */
export function deleteProject(id: string) {
  const chats = chatsIn(id).map((c) => c.id)
  projects.list = projects.list.filter((p) => p.id !== id)
  setOpen(id, false)
  deleteConversations(chats, async () => {
    await removeProject(id)
    await loadProjects()
  })
}

/** Whether Nektar is answering in one of the project's chats, which can't be deleted meanwhile. */
export const answeringIn = (id: string) => chat.busy && store.answering?.projectId === id
