// Turns run by the server (crates/nektar-server/src/turns): the page starts one, follows its
// events, and stops it. The reply is written and saved whether or not a page follows it. And the
// pictures ComfyUI makes in the background after a turn (turns/jobs.rs), followed the same way.
import { getJson, postJson, request } from './http'
import type { ConvSummary, ImageStep, Msg } from './convs.svelte'
import type { TurnEvent, TurnKind } from './server-types'

export type { TurnEvent } from './server-types'

/** What the reply is written with, as the page has it when it sends. How much the model
 * reasons isn't here: it's the chat's own (ConvSummary.reasoning), read when the turn starts. */
export interface TurnSettings {
  model: string
  temperature: number
  web: boolean
  maxTokens: number | null
}

/** What a turn does: a new question's reply (or an edited one's); a reply written again; a reply
 * that was cut off going on; "Summarize now", the summary kept on its message; or a summary of
 * what comes before `message`, for a fork. */
export type TurnStart = { conversation: ConvSummary; settings: TurnSettings } & (
  | {
      kind: 'send'
      question: Msg
      /** the id the page made for the reply */
      reply: string
      /** the skill the user chose, by id */
      skill: string | null
    }
  | {
      kind: 'again'
      /** the question answered again */
      asked: string
      reply: string
    }
  /** `reply`: the reply that goes on */
  | { kind: 'continue'; reply: string }
  | { kind: 'compact' }
  | { kind: 'summary'; message: string }
)

/** A turn as the server lists it: one the page started, or Nektar's look at pictures made in the
 * background ("event"), which the server starts. */
export interface TurnInfo {
  turn: string
  kind: TurnKind
  conversation: string
  /** the reply's id, for a turn that writes one */
  reply: string
  running: boolean
}

/** How a turn ended: its reply, or its summary, or why it has neither. */
export type TurnEnd = Extract<TurnEvent, { type: 'end' }>

/** Starts a turn; answers its id. */
export async function startTurn(start: TurnStart): Promise<string> {
  return (await postJson<{ turn: string }>('/turns', start)).turn
}

export async function stopTurn(turn: string) {
  await request(`/turns/${encodeURIComponent(turn)}/stop`, { method: 'POST' })
}

/** The turn being written in a conversation, if one is. */
export async function runningTurn(conversation: string): Promise<TurnInfo | undefined> {
  const response = await request('/turns?' + new URLSearchParams({ conversation }))
  return ((await response.json()) as TurnInfo[])[0]
}

/** A turn's events after the first `seen`, each with its number, until the turn ends or the
 * stream drops; a preview, which isn't numbered, with 0. */
export function turnEvents(
  turn: string,
  seen: number,
  signal: AbortSignal,
): AsyncGenerator<{ id: number; event: TurnEvent }> {
  return events(`/turns/${encodeURIComponent(turn)}/events`, seen, signal)
}

/** Pictures being made in the background, for step `at` of a reply, as the server lists them. */
export interface JobInfo {
  job: string
  conversation: string
  reply: string
  at: number
  step: ImageStep
  /** ComfyUI is done: the note that says so waits for the runner */
  landed: boolean
  /** Nektar looks at the pictures after the note */
  look: boolean
}

/** What happens to pictures being made in the background, in order: the step as it is now, with
 * the files it added to the reply; the newest preview; that ComfyUI is done; and at the end the
 * note that says how it went, with Nektar's look, if there is one (its reply, and its turn to
 * follow), or nothing when the reply that asked for the pictures is gone. */
export type JobEvent = Extract<TurnEvent, { type: 'step' | 'preview' | 'landed' | 'end' }>

/** The pictures being made in the background whose notes aren't in yet: all, or a
 * conversation's. */
export async function listJobs(conversation?: string): Promise<JobInfo[]> {
  const query = conversation ? '?' + new URLSearchParams({ conversation }) : ''
  return getJson('/jobs' + query)
}

export function jobEvents(
  job: string,
  seen: number,
  signal: AbortSignal,
): AsyncGenerator<{ id: number; event: JobEvent }> {
  return events(`/jobs/${encodeURIComponent(job)}/events`, seen, signal)
}

export async function stopJob(job: string) {
  await request(`/jobs/${encodeURIComponent(job)}/stop`, { method: 'POST' })
}

/** The note goes in without Nektar's look. */
export async function skipLook(job: string) {
  await request(`/jobs/${encodeURIComponent(job)}/skip`, { method: 'POST' })
}

/** Server-sent events after the first `seen`, each with its number (0: not numbered). */
async function* events<E>(
  path: string,
  seen: number,
  signal: AbortSignal,
): AsyncGenerator<{ id: number; event: E }> {
  const response = await request(path, {
    headers: { 'Last-Event-ID': String(seen) },
    signal,
  })
  if (!response.body) return
  const reader = response.body.getReader()
  const decoder = new TextDecoder()
  let buffer = ''
  try {
    for (;;) {
      const { value, done } = await reader.read()
      buffer += decoder.decode(value ?? new Uint8Array(), { stream: !done })
      const frames = buffer.split(/\r?\n\r?\n/)
      buffer = frames.pop() ?? ''
      for (const frame of frames) {
        let id = 0
        let data = ''
        for (const line of frame.split(/\r?\n/)) {
          if (line.startsWith('id:')) id = Number(line.slice(3).trim())
          else if (line.startsWith('data:')) data += line.slice(line.startsWith('data: ') ? 6 : 5)
        }
        // a comment that only keeps the stream open has neither
        if (!data) continue
        yield { id, event: JSON.parse(data) as E }
      }
      if (done) return
    }
  } finally {
    reader.cancel().catch(() => {})
  }
}

/** A message waiting in a branch's queue, as the server keeps it (store/queue.rs): sent after
 * `after`, with what was attached, the skill chosen for it and the settings it is written with. */
export interface QueuedMsg extends Pick<Msg, 'images' | 'docs' | 'files'> {
  /** the page's id for the question, which it keeps once sent */
  id: string
  conversation: string
  /** the message it follows; null for a chat's first */
  after: string | null
  /** the question it is a new version of, when it is an edit: it goes beside that question */
  edits?: string | null
  created: number
  /** it waits for the user to resume its queue */
  held: boolean
  /** the user asked to send it now */
  ahead: boolean
  content: string
  skill: string | null
  settings: TurnSettings
}

/** What the page sends to queue a message: the server sets the rest. */
export type QueueAsk = Omit<QueuedMsg, 'conversation' | 'created' | 'held' | 'ahead'>

/** A message sent from a queue, as the turn before it says when it ends. */
export type TurnNext = Extract<TurnEvent, { type: 'next' }>

const queuedPath = (id: string) => '/queue/' + encodeURIComponent(id)

/** A conversation's queued messages, every branch's, in the order they go. */
export const getQueue = (conversation: string): Promise<QueuedMsg[]> =>
  getJson('/queue?' + new URLSearchParams({ conversation }))

/** Queues a message in `conversation`, which the server saves first if it is new. */
export const postQueue = (conversation: ConvSummary, message: QueueAsk): Promise<QueuedMsg> =>
  postJson('/queue', { conversation, message })

/** Takes a message out of its queue; answers it. */
export async function removeQueued(id: string): Promise<QueuedMsg> {
  return (await request(queuedPath(id), { method: 'DELETE' })).json()
}

/** Sends a queued message now: the reply being written stops, and this one goes next. */
export async function sendQueued(id: string) {
  await request(queuedPath(id) + '/send', { method: 'POST' })
}

/** A held queue, the one after `after` in `conversation`, goes on; or is emptied. */
export async function changeQueue(
  how: 'resume' | 'clear',
  conversation: string,
  after: string | null,
) {
  await request('/queue/' + how, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ conversation, after }),
  })
}
