// Bringing something on the page into view that may be inside closed <details>: a step in a
// reply's work panel (WorkPanel.svelte), which closes once the reply is written.
import { drawMessage, scrollToMessage, threadWindow } from './thread-window.svelte'

/** Opens every closed <details> around `el`, so that it shows; answers whether any was. */
export function openAround(el: Element): boolean {
  let opened = false
  for (let at = el.parentElement; at; at = at.parentElement) {
    // a <details> shows its own <summary> closed: only what is past it needs it open
    const inSummary = el.closest('summary')?.parentElement === at
    if (at instanceof HTMLDetailsElement && !at.open && !inSummary) {
      at.open = true
      opened = true
    }
  }
  return opened
}

const nextFrame = () => new Promise((done) => requestAnimationFrame(done))

/** Goes to step `at` of reply `reply` (ImageStep.svelte's id): its message drawn and its work
 * panel opened, then the scroll. The panel opening changes the thread's height, and the thread
 * keeps what is on screen in place in the frame after (follow-end.svelte.ts): the scroll waits
 * for that, so that it isn't undone. */
export async function goToStep(reply: string, at: number) {
  const find = () => document.getElementById(`step-${reply}-${at}`)
  threadWindow.letGo()
  if (!(await drawMessage(reply))) return
  const step = find()
  if (step && openAround(step)) {
    await nextFrame()
    await nextFrame()
  }
  await scrollToMessage(reply, find)
}
