// A reply's work, in the order it was done: each round of tool calls with what the model thought
// and said before it, then the answer. The server keeps where each round ended (`rounds` on the
// reply, RoundEnd in server-types.ts); a reply saved before it kept them, or edited since, has
// none, and its work is one round, its text all answer. WorkPanel.svelte draws the rounds.
import type { Msg } from './conv-types'
import type { Phase } from './turn-state.svelte'
import type { RoundEnd, StepState, Step } from './server-types'
import { PHASES } from './turn-phases'

/** A step, with its place among the reply's steps. */
export interface PlacedStep {
  step: Step
  at: number
}

/** One round of the work: what the model thought, what it said, then the steps it took. */
export interface WorkRound {
  thought: string
  said: string
  steps: PlacedStep[]
}

/** A reply cut into its work and its answer. */
export interface TurnParts {
  work: WorkRound[]
  answer: string
}

/** The round ends that fit the reply as it is: in order, and within its reasoning, text and
 * steps. None when one doesn't: the text was edited, or the reply is from before. */
function fittingEnds(msg: Msg): RoundEnd[] {
  const ends = msg.rounds ?? []
  const steps = msg.steps?.length ?? 0
  const reasoning = msg.reasoning?.length ?? 0
  let last: RoundEnd = { reasoning: 0, content: 0, steps: 0 }
  for (const end of ends) {
    const inOrder =
      end.reasoning >= last.reasoning && end.content >= last.content && end.steps >= last.steps
    const within =
      end.reasoning <= reasoning && end.content <= msg.content.length && end.steps <= steps
    if (!inOrder || !within) return []
    last = end
  }
  return ends
}

/**
 * Cuts a reply into its rounds of work and its answer. Each round end the server kept closes a
 * round; what comes after the last is the round being written, or the answer:
 * - with steps of its own, while the reply is written, it is a round, its text what the model
 *   says before the steps (the answer comes later);
 * - with steps, once written (stopped among its tools, or from before round ends were kept), its
 *   text is the answer: the last the model said;
 * - with none, its text is the answer, and its thought a round of its own.
 */
export function turnParts(msg: Msg, writing: boolean): TurnParts {
  const steps = msg.steps ?? []
  const reasoning = msg.reasoning ?? ''
  const placed = (from: number, to?: number) =>
    steps.slice(from, to).map((step, i) => ({ step, at: from + i }))
  const work: WorkRound[] = []
  let from: RoundEnd = { reasoning: 0, content: 0, steps: 0 }
  for (const end of fittingEnds(msg)) {
    work.push({
      thought: reasoning.slice(from.reasoning, end.reasoning).trim(),
      said: msg.content.slice(from.content, end.content).trim(),
      steps: placed(from.steps, end.steps),
    })
    from = end
  }
  const thought = reasoning.slice(from.reasoning).trim()
  const text = msg.content.slice(from.content).trim()
  const rest = placed(from.steps)
  let answer = text
  if (rest.length && writing) {
    work.push({ thought, said: text, steps: rest })
    answer = ''
  } else if (rest.length || thought) {
    work.push({ thought, said: '', steps: rest })
  }
  return { work: work.filter((r) => r.thought || r.said || r.steps.length), answer }
}

/** A piece of a reply in the order it was written, for its work drawn between its text: a
 * stretch of work (rounds of thoughts and steps, without text), or text. */
export type FlowPart = { kind: 'work'; rounds: WorkRound[] } | { kind: 'text'; text: string }

/**
 * Lays a reply's rounds out as they were written, each text where it was: the thoughts and steps
 * between two texts make one stretch of work. A text never moves as the reply goes on: what is
 * written after it comes under it. The answer is the last text.
 */
export function turnFlow({ work, answer }: TurnParts): FlowPart[] {
  const flow: FlowPart[] = []
  let stretch: WorkRound[] = []
  const endStretch = () => {
    if (stretch.length) flow.push({ kind: 'work', rounds: stretch })
    stretch = []
  }
  for (const round of work) {
    if (round.thought) stretch.push({ thought: round.thought, said: '', steps: [] })
    if (round.said) {
      endStretch()
      flow.push({ kind: 'text', text: round.said })
    }
    if (round.steps.length) {
      // after the round's own thought, with no text between: the same round
      const thought = stretch.at(-1)
      if (round.thought && !round.said && thought) thought.steps = round.steps
      else stretch.push({ thought: '', said: '', steps: round.steps })
    }
  }
  endStretch()
  if (answer) flow.push({ kind: 'text', text: answer })
  return flow
}

/** How a step goes: on, done, failed or stopped. */
export type StepGoes = 'going' | 'ok' | 'err' | 'stopped'

export function stepGoes({ state }: { state: StepState }): StepGoes {
  if (state === 'run' || state === 'queued' || state === 'running') return 'going'
  return state
}

/** What a step says it does, or did, as it goes: a verb for each of the ways. A step saved with no
 * state, or with one this page doesn't know, isn't going on, so it says what it did. */
export function stepVerb(step: { state: StepState }, verbs: Record<StepGoes, string>): string {
  const goes: string | undefined = stepGoes(step)
  return goes !== undefined && Object.hasOwn(verbs, goes) ? verbs[goes as StepGoes] : verbs.ok
}

/** The steps in all the rounds. */
export const allSteps = (work: WorkRound[]) => work.flatMap((r) => r.steps)

/** The characters the model thought in all the rounds. */
const thoughtLength = (work: WorkRound[]) => work.reduce((n, r) => n + r.thought.length, 0)

/** What a reply's work comes to, or a stretch of it. */
export interface WorkCounts {
  /** the rounds that took steps */
  rounds: number
  steps: number
  failed: number
  /** the characters the model thought */
  thought: number
}

export function workCounts(work: WorkRound[]): WorkCounts {
  const steps = allSteps(work)
  return {
    rounds: work.filter((r) => r.steps.length).length,
    steps: steps.length,
    failed: steps.filter(({ step }) => stepGoes(step) === 'err').length,
    thought: thoughtLength(work),
  }
}

/** A time in seconds as the work's summary says it: "8 s", "6 min 12 s", "1 h 4 min". */
export function took(seconds: number): string {
  const s = Math.max(0, Math.round(seconds))
  if (s < 60) return `${s} s`
  const min = Math.floor(s / 60)
  if (min < 60) return `${min} min ${s % 60} s`
  return `${Math.floor(min / 60)} h ${min % 60} min`
}

/** What a phase of the turn says the model does now. */
export const phaseSaid = (phase: Phase): string => PHASES[phase].said

/** What a step in progress is doing, in a few words beside the phase: the first line of the
 * code that runs, the query searched, the repository cloned. Empty for others. */
export function stepDetail(step: Step): string {
  switch (step.kind) {
    case 'run':
      return (
        step.code
          .split('\n')
          .find((line) => line.trim())
          ?.trim() ?? ''
      )
    case 'clone':
      return step.repo
    case 'download':
      return step.url
    case 'search':
    case 'imagesearch':
      return step.q
    case 'open':
      return step.url
    case 'proposal':
      return `${step.document_type} ${step.topic}`
    case 'memory':
      return step.line ?? step.query ?? ''
    case 'training':
      return step.jobs.map((job) => job.name).join(', ') || (step.name ?? '')
    case 'install':
    case 'read':
    case 'document':
    case 'image':
    case 'view':
    case 'map':
    case 'compact':
    case 'unread':
      return ''
    default:
      return noKind(step)
  }
}

/** Where every kind of step has been dealt with: a new kind the server writes is a type error
 * here until it is. A step of a kind this page doesn't know, as a newer server or an imported
 * chat may have, shows as nothing. */
export const noKind = (_left: never): string => ''
