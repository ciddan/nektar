// Where a turn's time went, in the phases the runners report: FastFlowLM in its usage chunk,
// llama.cpp in its timings.
import type { Turn } from '../monitor-api'

export type PhaseKey = 'load' | 'prompt' | 'write' | 'other'

export interface Phase {
  key: PhaseKey
  name: string
  /** a CSS colour (app.css: --ph-*) */
  color: string
  help: string
}

/** In the order they happen, which is also the legend's and the stack's order. */
export const PHASES: Phase[] = [
  {
    key: 'load',
    name: 'Model load',
    color: 'var(--ph-load)',
    help: 'loading the model into memory, when another one was in use',
  },
  {
    key: 'prompt',
    name: 'Prompt reading',
    color: 'var(--ph-prompt)',
    help: 'reading the prompt, up to the first token',
  },
  { key: 'write', name: 'Writing', color: 'var(--ph-write)', help: 'writing the reply' },
  {
    key: 'other',
    name: 'Other',
    color: 'var(--ph-other)',
    help: 'the rest of the turn: the HTTP round trip, web searches',
  },
]

/** A turn with its phases in seconds; "other" is what the runner's durations leave of the wall
 * time. */
export interface ProfiledTurn extends Turn {
  phases: Record<PhaseKey, number>
  /** the whole turn in seconds: the wall time, or the runner's durations when they add up to more */
  total_s: number
  /** tokens written per second over the whole turn, prompt reading included */
  overallTps: number
  /** the share of the prompt the runner's prompt cache already had, 0-1 */
  cacheShare: number
}

export function profileTurn(t: Turn): ProfiledTurn {
  const timed = t.load_s + t.prefill_s + t.decode_s
  const phases = {
    load: t.load_s,
    prompt: t.prefill_s,
    write: t.decode_s,
    other: Math.max(0, t.wall_s - timed),
  }
  const total = timed + phases.other
  return {
    ...t,
    phases,
    total_s: total,
    overallTps: total > 0 ? t.completion_tokens / total : 0,
    cacheShare: t.prompt_tokens > 0 ? t.cached_tokens / t.prompt_tokens : 0,
  }
}
