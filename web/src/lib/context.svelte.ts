// How full a conversation leaves the model's context, and where to cut it when it gets too full.
//
// A conversation is compacted by having the model summarize its older messages. The messages stay
// on screen and on disk; the summary is kept on the first message after the cut, and from then on
// the model is sent the summary in place of the messages before it.
import type { Msg } from './convs.svelte'
import { engine, readsImages } from './engine.svelte'

/** A turn compacts the conversation first when sending it would fill more than this share of the
 * context, which leaves the rest for the reply. */
export const COMPACT_AT = 0.7
/** A compaction keeps the latest messages that fit in this share of the context. */
const KEEP = 0.25
/** About this many characters to a token, where the model hasn't counted: on the low side, as
 * text with numbers and code takes more tokens than prose, and too low a guess overfills. */
const CHARS_PER_TOKEN = 3
/** About what a picture takes, where the model hasn't counted. */
const IMAGE_TOKENS = 768

/** A user turn with documents, as the model is sent it: their text first, each with its name,
 * then what the user wrote. */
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

/** The context a model runs with, in tokens, as its runner reports it. */
export function contextSize(model: string | null): number | null {
  if (!model) return null
  const listed = engine.models.find((m) => m.id === model)?.context_length
  if (listed) return listed
  const health = engine.health
  return health?.model === model && health.context_tokens ? health.context_tokens : null
}

/** Where what is sent begins: the latest message holding a summary, or the first. The first
 * may hold one too, of messages deleted or left out of a fork. */
export function sentFrom(messages: Msg[]): number {
  for (let i = messages.length - 1; i > 0; i--) {
    if (messages[i]!.summary) return i
  }
  return 0
}

/** A guess at a text's tokens. */
export const guessTokens = (text: string) => Math.ceil(text.length / CHARS_PER_TOKEN)

/** A guess at the tokens a message takes when it is sent. */
function guessMessage(m: Msg): number {
  const reasoning = m.role === 'assistant' ? (m.reasoning ?? '') : ''
  const pictures = m.images?.length && readsImages() ? m.images.length * IMAGE_TOKENS : 0
  // the skills it loaded go with it
  const skills =
    m.skills
      ?.map(
        (s) =>
          s.name +
          s.text +
          (s.files ?? []).map((f) => f.name + f.description + (f.what ?? '')).join(''),
      )
      .join('') ?? ''
  // and the code it ran, with the start of what it printed (the server's run_exchange)
  const runs =
    m.steps
      ?.map((s) =>
        s.kind === 'run' && s.state !== 'run'
          ? s.code.slice(0, 4000) +
            (s.stdout ?? '').slice(0, 1500) +
            (s.stderr ?? '').slice(0, 1500)
          : '',
      )
      .join('') ?? ''
  return guessTokens(msgText(m) + reasoning + skills + runs) + pictures
}

/** A guess at the tokens messages take when they are sent. */
export const guessMessages = (messages: Msg[]) =>
  messages.reduce((sum, m) => sum + guessMessage(m), 0)

/**
 * About how many tokens sending the first `end` messages takes, with the system prompt `system`.
 * The model's own count for the latest reply sent the same way stands in for everything up to
 * and including that reply; what came after it is guessed.
 */
export function tokensUsed(messages: Msg[], end: number, system: string): number {
  const shown = messages.slice(0, end)
  const from = sentFrom(shown)
  for (let k = shown.length - 1; k > from; k--) {
    const stats = shown[k]!.stats
    if (shown[k]!.role !== 'assistant' || !stats?.prompt || (stats.from ?? 0) !== from) continue
    const reply = stats.out ?? guessMessage(shown[k]!)
    return stats.prompt + reply + guessMessages(shown.slice(k + 1))
  }
  const summary = shown[from]?.summary ?? ''
  return guessTokens(system + summary) + guessMessages(shown.slice(from))
}

/** The last user message before `end`: a turn's own question, which is always kept. */
function lastQuestion(messages: Msg[], end: number): number {
  for (let i = end - 1; i >= 0; i--) {
    if (messages[i]!.role === 'user') return i
  }
  return -1
}

/**
 * Where to cut the first `end` messages so that what is kept fits in KEEP of the context: at a
 * user message, keeping at least the last one. With `all`, everything before the last question
 * is summarized. Null when there is nothing new to summarize.
 */
export function cutFor(messages: Msg[], end: number, size: number, all = false): number | null {
  const from = sentFrom(messages.slice(0, end))
  const question = lastQuestion(messages, end)
  if (question <= from) return null
  if (all) return question
  let cut = question
  let kept = guessMessages(messages.slice(question, end))
  for (let i = question - 1; i > from; i--) {
    kept += guessMessage(messages[i]!)
    if (kept > KEEP * size) break
    if (messages[i]!.role === 'user') cut = i
  }
  return cut
}

/** There is something before the last question that a compaction would summarize. */
export const canCompact = (messages: Msg[]) =>
  lastQuestion(messages, messages.length) > sentFrom(messages)
