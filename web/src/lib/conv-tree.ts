// A conversation's tree of messages: the branch shown and the others, and what is done to them
// here, with nothing saved (convs.svelte.ts) and nothing followed (chat.svelte.ts).
import type { Conv, ConvSummary, Msg, StoredConv } from './conv-types'

/** A new message, to follow the shown branch's last. */
export function newMsg(conv: Conv, fields: Pick<Msg, 'role' | 'content'> & Partial<Msg>): Msg {
  return {
    id: crypto.randomUUID(),
    parent: conv.messages.at(-1)?.id ?? null,
    created: Date.now(),
    ...fields,
  }
}

/** The branch to `leaf` out of all of a conversation's messages, and the others. Without a
 * leaf that is one of them, the branch to the newest message. */
function splitBranch(all: Msg[], leaf: string | null | undefined) {
  const byId = new Map(all.map((m) => [m.id, m]))
  const newest = all.reduce<Msg | undefined>(
    (n, m) => (!n || m.created >= n.created ? m : n),
    undefined,
  )
  let at = (leaf ? byId.get(leaf) : undefined) ?? newest
  const shown: Msg[] = []
  while (at && !shown.includes(at)) {
    shown.push(at)
    at = at.parent ? byId.get(at.parent) : undefined
  }
  shown.reverse()
  const on = new Set(shown)
  return { messages: shown, branches: all.filter((m) => !on.has(m)) }
}

/** The page's conversation from the server's. */
export function fromStored({ leaf, messages, ...summary }: StoredConv): Conv {
  return { ...summary, ...splitBranch(messages, leaf) }
}

/** The conversation without its messages, as the server's list has it. */
export const summaryOf = ({
  id,
  title,
  created,
  updated,
  promptId,
  reasoning,
  speak,
  memories,
  projectId,
}: ConvSummary): ConvSummary => ({
  id,
  title,
  created,
  updated,
  promptId,
  reasoning: reasoning ?? null,
  speak: speak ?? false,
  memories: memories ?? null,
  projectId: projectId ?? null,
})

/** The messages beside each other: those following the same message, by its id ('' for first
 * messages), oldest first. */
export function siblingsByParent(conv: Conv): Map<string, Msg[]> {
  const byParent = new Map<string, Msg[]>()
  for (const m of [...conv.messages, ...conv.branches]) {
    const key = m.parent ?? ''
    byParent.set(key, [...(byParent.get(key) ?? []), m])
  }
  for (const siblings of byParent.values())
    siblings.sort((a, b) => a.created - b.created || a.id.localeCompare(b.id))
  return byParent
}

/** Shows the branch through `m`: to the newest message after it, or to it when none follows. */
export function showThrough(conv: Conv, m: Msg) {
  const all = [...conv.messages, ...conv.branches]
  const children = new Map<string, Msg[]>()
  for (const o of all) if (o.parent) children.set(o.parent, [...(children.get(o.parent) ?? []), o])
  let newest = m
  const under = [m]
  for (let o = under.pop(); o; o = under.pop()) {
    if (o.created > newest.created) newest = o
    under.push(...(children.get(o.id) ?? []))
  }
  Object.assign(conv, splitBranch(all, newest.id))
}

/** Takes one message out, as the server does: the messages after it follow the one before it,
 * and those with no summary of their own take its summary of what came before. The shown
 * branch goes on through them, or ends at the one before it when it was the last. Answers whether
 * it was there. */
export function dropMessage(conv: Conv, m: Msg): boolean {
  const all = [...conv.messages, ...conv.branches]
  if (!all.includes(m)) return false
  const leaf = conv.messages.at(-1)
  for (const child of all) {
    if (child.parent !== m.id) continue
    child.parent = m.parent
    if (m.summary && !child.summary) child.summary = m.summary
  }
  const kept = all.filter((o) => o !== m)
  // with no message before it, the server shows the newest, as the page does with no leaf
  const shown = leaf === m ? m.parent : leaf?.id
  Object.assign(conv, splitBranch(kept, shown))
  return true
}

/** Starts a branch beside question `m`, with `text` in its place and its pictures and documents:
 * the shown branch ends with the new question, and the messages from `m` on become another
 * branch. Answers the new question, which is saved with its reply. */
export function branchQuestion(conv: Conv, m: Msg, text: string): Msg | undefined {
  const at = conv.messages.indexOf(m)
  if (at < 0 || m.role !== 'user') return
  conv.branches.push(...conv.messages.splice(at))
  const { images, docs, files, summary, deleted } = m
  const question = newMsg(conv, {
    role: 'user',
    content: text,
    images,
    docs,
    files,
    summary,
    deleted,
  })
  conv.messages.push(question)
  return question
}

/** Sets the shown branch's last reply aside, as another branch, for one written again. */
export function setReplyAside(conv: Conv) {
  const reply = conv.messages.at(-1)
  if (reply?.role !== 'assistant') return
  conv.messages.pop()
  conv.branches.push(reply)
}

/** Message `id` of `conv`, on the shown branch or beside it. */
export const known = (conv: Conv, id: string) =>
  [...conv.messages, ...conv.branches].find((m) => m.id === id)

/** Message `m` in `conv`, as the server put it there: on the shown branch, if it follows its end,
 * else beside it. A new version of a question on the shown branch, `edit` (a queued edit), is
 * shown in its place, as the server shows it. */
export function place(conv: Conv, m: Msg, edit = false) {
  if ([...conv.messages, ...conv.branches].some((n) => n.id === m.id)) return
  const parent = m.parent ?? null
  if ((conv.messages.at(-1)?.id ?? null) === parent) return void conv.messages.push(m)
  const beside = edit ? conv.messages.findIndex((n) => (n.parent ?? null) === parent) : -1
  if (beside < 0) return void conv.branches.push(m)
  conv.branches.push(...conv.messages.splice(beside))
  conv.messages.push(m)
}
