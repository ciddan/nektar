// Bringing something on the page into view that may be inside closed <details>: a step in a
// reply's work panel (WorkPanel.svelte), which closes once the reply is written.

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

/** Scrolls `el` to the middle of the screen, opening what it is in first. What opened makes
 * the page taller, and a thread that follows its end goes back to it in the frame after: the
 * scroll waits for that, so that the reader's jump is the last word. */
export async function showInPage(el: Element) {
  if (openAround(el)) {
    await nextFrame()
    await nextFrame()
  }
  const still = matchMedia('(prefers-reduced-motion: reduce)').matches
  el.scrollIntoView({ behavior: still ? 'auto' : 'smooth', block: 'center' })
}
