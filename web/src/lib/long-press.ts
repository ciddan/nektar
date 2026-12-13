/** How long a finger rests on an element before it is a long press, in milliseconds. */
export const LONG_PRESS_MS = 500
/** How far the finger may move meanwhile, in pixels: further is a scroll. */
const SLOP = 10

/**
 * Calls `onpress` when a finger rests on the element: what selects on a touch screen, where
 * there is no Ctrl-click. The click the finger's lifting makes is then swallowed, and so is the
 * menu the browser would open. A mouse or a pen is left to its clicks.
 */
export function longPress(node: HTMLElement, onpress: () => void) {
  let press = onpress
  let timer: ReturnType<typeof setTimeout> | undefined
  let start = { x: 0, y: 0 }
  /** the press happened: the click that ends it isn't one */
  let pressed = false

  const cancel = () => {
    clearTimeout(timer)
    timer = undefined
  }
  const onpointerdown = (event: PointerEvent) => {
    if (event.pointerType !== 'touch' || !event.isPrimary) return
    pressed = false
    start = { x: event.clientX, y: event.clientY }
    timer = setTimeout(() => {
      timer = undefined
      pressed = true
      navigator.vibrate?.(10)
      press()
    }, LONG_PRESS_MS)
  }
  const onpointermove = (event: PointerEvent) => {
    if (timer && Math.hypot(event.clientX - start.x, event.clientY - start.y) > SLOP) cancel()
  }
  const onclick = (event: MouseEvent) => {
    if (!pressed) return
    pressed = false
    event.preventDefault()
    event.stopPropagation()
  }
  const oncontextmenu = (event: Event) => {
    if (timer || pressed) event.preventDefault()
  }

  node.addEventListener('pointerdown', onpointerdown)
  node.addEventListener('pointermove', onpointermove)
  node.addEventListener('pointerup', cancel)
  node.addEventListener('pointercancel', cancel)
  node.addEventListener('click', onclick, true)
  node.addEventListener('contextmenu', oncontextmenu)
  return {
    update(next: () => void) {
      press = next
    },
    destroy() {
      cancel()
      node.removeEventListener('pointerdown', onpointerdown)
      node.removeEventListener('pointermove', onpointermove)
      node.removeEventListener('pointerup', cancel)
      node.removeEventListener('pointercancel', cancel)
      node.removeEventListener('click', onclick, true)
      node.removeEventListener('contextmenu', oncontextmenu)
    },
  }
}
