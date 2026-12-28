// The limits among the page's settings: how many, how large, how long. The server declares each
// one, with its default and its bounds (crates/nektar-server/src/page_limits.rs), and the page has
// the table from there (`LIMITS` in server-types.ts). Nothing here or in a card names a number of
// one again. LimitField.svelte draws one in Settings.
import { LIMITS, type LimitKey } from './server-types'

/** A limit's default, and the least and most it may be. */
export interface Bounds {
  default: number
  least: number
  most: number
}

/** Every limit, by its key in the settings. */
export type Limits = Record<LimitKey, number>

const KEYS = Object.keys(LIMITS) as LimitKey[]

/** A whole number within `bounds`; their default for anything else. */
export function within(value: unknown, bounds: Bounds) {
  if (typeof value !== 'number' || !Number.isInteger(value)) return bounds.default
  return Math.min(Math.max(value, bounds.least), bounds.most)
}

/** Every limit as `stored` has it, within its bounds; the default of one it has nothing for. */
export function limitsFrom(stored: Partial<Record<LimitKey, unknown>>): Limits {
  return Object.fromEntries(KEYS.map((key) => [key, within(stored[key], LIMITS[key])])) as Limits
}
