// Turns run by the server (crates/nektar-server/src/turns): the page starts one, follows its
// events, and stops it. The reply is written and saved whether or not a page follows it. And the
// pictures ComfyUI makes in the background after a turn (turns/jobs.rs), followed the same way.
import { getJson, postJson, request } from './http'
import type { ConvSummary, ImageStep, Msg } from './convs.svelte'
import type { TurnEvent, TurnKind } from './server-types'

export type { TurnEvent } from './server-types'

/** What the reply is written with, as the page has it when it sends. */
export interface TurnSettings {
  model: string
  temperature: number
  reasoning: boolean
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
