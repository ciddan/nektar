// Whether the open chat's find bar (FindBar.svelte) is shown: Ctrl+F (⌘F on a Mac) opens it
// in the chat, and the phone's top bar has a button for it (TopBar.svelte).

export const findBar = $state({
  open: false,
  /** counts each time it is asked for, open already or not: the caret goes to it each time */
  asked: 0,
})

/** Shows the find bar, the caret in it and what was typed in it selected. */
export function openFindBar() {
  findBar.open = true
  findBar.asked++
}
