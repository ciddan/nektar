// What is typed into a number field, read as the number to save. A field takes one of these
// (NumberField.svelte), so that what is no number, too small or left empty means one thing in each
// kind of field, and no card reads for itself.
import { type Bounds, within } from './limits'

/** The number typed; nothing for an empty field, and for what is no number. */
export function numberIn(text: string): number | undefined {
  const n = text.trim() ? Number(text) : NaN
  return Number.isFinite(n) ? n : undefined
}

/** A whole number above 0; nothing for anything else, which is then not saved. */
export function countIn(text: string): number | undefined {
  const n = numberIn(text)
  return n !== undefined && Number.isInteger(n) && n > 0 ? n : undefined
}

/** A number that may be left out: its whole part, or none when that isn't above 0. */
export function wholeOrNone(text: string): number | null {
  const n = Math.trunc(numberIn(text) ?? 0)
  return n > 0 ? n : null
}

/** A number there always is: the one typed, or the one saved. */
export const numberOr = (saved: number) => (text: string) => numberIn(text) ?? saved

/** The same of a number that is whole. */
export const wholeOr = (saved: number) => (text: string) => Math.trunc(numberIn(text) ?? saved)

/** A whole number kept within `bounds`; their default for anything else. */
export const boundedBy = (bounds: Bounds) => (text: string) => within(numberIn(text), bounds)
