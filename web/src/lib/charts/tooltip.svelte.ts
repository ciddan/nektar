// One tooltip for every chart on the page. Text is set through Svelte's text bindings, never
// as HTML, so names and values cannot inject markup.

export interface TipRow {
  /** the series colour, drawn as a short line key */
  color?: string
  /** the number, shown first and strongest */
  value: string
  /** what it is */
  name: string
}

export const tip = $state({ open: false, x: 0, y: 0, title: '', rows: [] as TipRow[] })

/** Shows the tooltip near the pointer, or beside the focused element for the keyboard. */
export function showTip(e: PointerEvent | FocusEvent, title: string, rows: TipRow[]) {
  if (e instanceof PointerEvent) {
    tip.x = e.clientX
    tip.y = e.clientY
  } else {
    const r = (e.currentTarget as Element).getBoundingClientRect()
    tip.x = r.left + r.width / 2
    tip.y = r.top
  }
  tip.title = title
  tip.rows = rows
  tip.open = true
}

export function hideTip() {
  tip.open = false
}
