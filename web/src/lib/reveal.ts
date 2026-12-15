// Bringing something on the page into view that may be inside closed <details>: a step in a
// reply's work panel (WorkPanel.svelte), which closes once the reply is written.

/** Opens every closed <details> around `el`, so that it shows. */
export function openAround(el: Element) {
  for (let at = el.parentElement; at; at = at.parentElement) {
    // a <details> shows its own <summary> closed: only what is past it needs it open
    const inSummary = el.closest('summary')?.parentElement === at
    if (at instanceof HTMLDetailsElement && !at.open && !inSummary) at.open = true
  }
}

/** Step `at` of reply `reply` as the page draws it (ImageStep.svelte's id), its work panel
 * opened to show it: for scrollToMessage to scroll to. */
export function openStep(reply: string, at: number): Element | null {
  const step = document.getElementById(`step-${reply}-${at}`)
  if (step) openAround(step)
  return step
}
