// What a conversation's messages become in a chat request.
import type { ApiMessage, ContentPart } from './api'
import type { Msg } from './convs.svelte'
import { readsImages } from './engine.svelte'
import type { UsedSkill } from './skills.svelte'
import { attachmentPath } from './store-api'

/** The tool the model loads a skill with. */
export const SKILL_TOOL = 'use_skill'

/** A user turn with documents: their text first, each with its name, then what the user wrote. */
export function msgText(m: Msg): string {
  if (!m.docs?.length) return m.content || ''
  return (
    m.docs
      .map(
        (d) =>
          `Attached document "${d.name}"` +
          (d.pages ? ` (${d.pages} ${d.pages === 1 ? 'page' : 'pages'})` : '') +
          ':\n\n' +
          (d.text || '(no text: the pages are attached as images)'),
      )
      .join('\n\n---\n\n') +
    '\n\n---\n\n' +
    (m.content || '')
  )
}

export function apiMsg(m: Msg): ApiMessage {
  const t = msgText(m)
  const content =
    m.images?.length && readsImages()
      ? [
          ...(t ? [{ type: 'text' as const, text: t }] : []),
          ...m.images.map((hash) => ({
            type: 'image_url' as const,
            image_url: { url: attachmentPath(hash) },
          })),
        ]
      : t
  const out: ApiMessage = { role: m.role, content }
  if (m.role === 'assistant' && m.reasoning?.trim()) out.reasoning_content = m.reasoning
  return out
}

/** The call that loads `skills`, and the instructions it answered with: as the model asked for
 * them, or as if it had, for a skill the user chose. */
export function skillExchange(skills: UsedSkill[], key: string): ApiMessage[] {
  if (!skills.length) return []
  const ids = skills.map((_, i) => `call_skill_${key}_${i}`)
  return [
    {
      role: 'assistant',
      content: '',
      tool_calls: skills.map((s, i) => ({
        id: ids[i]!,
        type: 'function' as const,
        function: { name: SKILL_TOOL, arguments: JSON.stringify({ name: s.name }) },
      })),
    },
    ...skills.map((s, i): ApiMessage => ({
      role: 'tool',
      tool_call_id: ids[i]!,
      name: SKILL_TOOL,
      content: skillText(s),
    })),
  ]
}

/** What loading a skill gives the model. */
export const skillText = (s: UsedSkill) =>
  `Skill "${s.name}". Follow these instructions:\n\n${s.text.trim()}`

/** Messages as a request sends them: a reply that loaded skills comes after the call that
 * loaded them, so later turns still follow them. `first`: the position of `msgs[0]` in its
 * conversation, which names the calls. */
export function apiMsgs(msgs: Msg[], first = 0): ApiMessage[] {
  return joinNeighbours(
    msgs.flatMap((m, k) => [
      ...(m.role === 'assistant' && m.skills?.length
        ? skillExchange(m.skills, String(first + k))
        : []),
      apiMsg(m),
    ]),
  )
}

/** Two questions or two answers in a row, as deleting the message between them leaves, joined
 * into one: chat templates expect a question, then its answer. */
export function joinNeighbours(msgs: ApiMessage[]): ApiMessage[] {
  const joined: ApiMessage[] = []
  for (const m of msgs) {
    const before = joined.at(-1)
    if (before && before.role === m.role && plain(before) && plain(m)) {
      joined[joined.length - 1] = { ...before, content: joinContent(before.content, m.content) }
    } else joined.push(m)
  }
  return joined
}

/** A question or an answer, not a tool call or its result. */
const plain = (m: ApiMessage) =>
  (m.role === 'user' || m.role === 'assistant') && !m.tool_calls?.length

const parts = (content: ApiMessage['content']): ContentPart[] =>
  typeof content === 'string' ? (content ? [{ type: 'text', text: content }] : []) : content

function joinContent(a: ApiMessage['content'], b: ApiMessage['content']): ApiMessage['content'] {
  if (typeof a === 'string' && typeof b === 'string') return [a, b].filter(Boolean).join('\n\n')
  return [...parts(a), ...parts(b)]
}

/** The skills loaded in `msgs`, each once, as last loaded. */
export function skillsIn(msgs: Msg[]): UsedSkill[] {
  const byName = new Map<string, UsedSkill>()
  for (const m of msgs) for (const s of m.skills ?? []) byName.set(s.name, s)
  return [...byName.values()]
}

/** The system prompt goes first. Qwen's chat templates take one system message, at the start,
 * so it is merged into one that is already there (web search's) rather than added beside it. */
export function withSystemPrompt(msgs: ApiMessage[], sys: string): ApiMessage[] {
  const sp = sys.trim()
  if (!sp) return msgs
  const first = msgs[0]
  if (first?.role === 'system')
    return [{ ...first, content: sp + '\n\n' + String(first.content) }, ...msgs.slice(1)]
  return [{ role: 'system', content: sp }, ...msgs]
}
