/**
 * Calls `close` on a click anywhere but in the element: what closes a menu. On the menu's button,
 * a click in the menu closes it too; on what holds both, only a click outside does.
 *
 * It listens as the click goes down the page, before any handler on the way can stop it.
 */
export function clickElsewhere(node: HTMLElement, close: () => void) {
  let onElsewhere = close
  const onclick = (event: MouseEvent) => {
    if (!(event.target instanceof Node && node.contains(event.target))) onElsewhere()
  }
  window.addEventListener('click', onclick, true)
  return {
    update(next: () => void) {
      onElsewhere = next
    },
    destroy() {
      window.removeEventListener('click', onclick, true)
    },
  }
}
