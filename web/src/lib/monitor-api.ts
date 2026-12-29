// What the server measures of its turns (the Monitor), and whether it reports it elsewhere.
import { getJson } from './http'
import type { Runner, TelemetryStatus } from './server-types'

export interface Turn {
  at: number
  model: string | null
  runner?: Runner
  prompt_tokens: number
  completion_tokens: number
  cached_tokens: number
  wall_s: number
  load_s: number
  prefill_s: number
  decode_s: number
  prefill_tps: number
  decode_tps: number
  prefix_cache: Record<string, unknown> | null
  /** with speculative decoding: tokens drafted, and kept */
  draft_tokens?: number
  draft_accepted?: number
  /** what the prompt was made of: the server's guess at each part's tokens (prompt_parts.rs) */
  parts?: PromptParts | null
  /** a llama.cpp model's tokenizer counted the parts, rather than the server guessing them */
  parts_counted?: boolean
  /** with parts counted: how many pictures the prompt had, which the tokenizer doesn't count */
  pictures?: number
  /** with pictures counted: the prompt counted again without them, template and all */
  text_tokens?: number
}

export interface PromptParts {
  system: number
  /** none in a turn kept from before there were memories */
  memories?: number
  tools: number
  skills: number
  messages: number
  files: number
  results: number
}

/** Telemetry as the server started with it: set in its config file, shown here. */
export const telemetryStatus = () => getJson<TelemetryStatus>('/telemetry')

export const profile = async () => (await getJson<{ turns: Turn[] }>('/profile')).turns
