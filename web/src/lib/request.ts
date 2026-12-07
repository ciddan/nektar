// What a conversation's messages become in a chat request.
import type { ApiMessage } from './api'
import type { Msg } from './convs.svelte'
import { readsImages } from './engine.svelte'
import { attachmentPath } from './store-api'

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
