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

export const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms))

export const load = <T>(k: string): T | null => {
  try {
    return JSON.parse(localStorage.getItem(k) ?? 'null') as T | null
  } catch {
    return null
  }
}

export const save = (k: string, v: unknown): boolean => {
  try {
    localStorage.setItem(k, JSON.stringify(v))
    return true
  } catch {
    return false
  }
}

/** A size in bytes as text: GB, MB, KB or B. */
export function byteSize(n: number): string {
  if (n >= 1e9) return fmt(n / 1e9) + ' GB'
  if (n >= 1e6) return fmt(n / 1e6) + ' MB'
  if (n >= 1e3) return fmt(n / 1e3) + ' KB'
  return nf(n) + ' B'
}
