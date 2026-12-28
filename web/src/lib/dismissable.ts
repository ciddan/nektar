import { clickElsewhere } from './click-elsewhere'

/** What a menu tells `dismissable`: whether it is open, and how it closes. */
export interface Dismissal {
  open: boolean
  close: () => void
}

/**
 * Closes a menu the two ways one is dismissed: a click anywhere but in the element
 * (click-elsewhere.ts), and Escape.
 *
 * Escape is the menu's only while it is open. It is taken as the key goes down the page and
 * marked as handled, so the chat's own Escape, which stops a reply (views/Chat.svelte), leaves it
 * alone. While the menu is closed the key isn't touched, and stops the reply as ever. A key that
 * something else has already handled closes that, not the menu.
 */
export function dismissable(node: HTMLElement, dismissal: Dismissal) {
  let current = dismissal
  const clicks = clickElsewhere(node, () => current.close())
  const onkeydown = (event: KeyboardEvent) => {
    if (event.key !== 'Escape' || !current.open || event.defaultPrevented) return
    event.preventDefault()
    current.close()
  }
  window.addEventListener('keydown', onkeydown, true)
  return {
    update(next: Dismissal) {
      current = next
    },
    destroy() {
      clicks.destroy()
      window.removeEventListener('keydown', onkeydown, true)
    },
  }
}
