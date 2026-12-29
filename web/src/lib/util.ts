/** Text for HTML, in an element or inside a quoted attribute alike. */
export const esc = (s: unknown): string =>
  String(s)
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;')

/** A link only for http and https addresses: a javascript: one would run on a click. */
export const webUrl = (u: unknown): string =>
  /^https?:\/\//i.test(String(u ?? '')) ? String(u) : '#'

/** A number with `d` decimals. */
export const fmt = (v: number, d = 1): string =>
  Number(v).toLocaleString(undefined, { minimumFractionDigits: d, maximumFractionDigits: d })

/** A whole number with digit grouping. */
export const nf = (n: number): string => Number(n).toLocaleString()

/** A model id as a name: qwen3.6-hauhau:35b-a3b -> Qwen3.6-Hauhau:35b-A3b */
export const pretty = (id: string | null | undefined): string =>
  String(id ?? '')
    .split('-')
    .map((w) => (w ? w[0]!.toUpperCase() + w.slice(1) : w))
    .join('-')

export const host = (u: string): string => {
  try {
    return new URL(u).hostname.replace(/^www\./, '')
  } catch {
    return ''
  }
}

/** A text field's value, or null when it's empty. */
export const textOrNull = (value: string): string | null => value.trim() || null

/** Why something failed, in words, from whatever was thrown. */
export const errorMessage = (error: unknown): string =>
  error instanceof Error ? error.message : String(error)

/** Settles after `ms` milliseconds. */
export const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms))

/**
 * Tells the newest of several requests for the same thing from those it overtook, as the answers
 * may come in another order. `next` begins one, and `same` goes on with the newest: each answers
 * a check, which is false once another has begun.
 */
export function latest() {
  let begun = 0
  const same = () => {
    const mine = begun
    return () => mine === begun
  }
  return {
    next() {
      begun++
      return same()
    },
    same,
  }
}

/** Bytes in a GB, as memory is sold and as the server counts: 1024³, so a 16 GB card reads 16. */
export const GB = 1024 ** 3

/** A size in bytes as text: GB, MB, KB or B, each 1024 of the next. */
export function byteSize(n: number): string {
  if (n >= GB) return fmt(n / GB) + ' GB'
  if (n >= 1024 ** 2) return fmt(n / 1024 ** 2) + ' MB'
  if (n >= 1024) return fmt(n / 1024) + ' KB'
  return nf(n) + ' B'
}
