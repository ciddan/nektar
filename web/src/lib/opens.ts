// Opening a <details> as the page says, only when what it says changes. `<details {open}>` writes
// it along with everything else drawn there: beside a count of what is being written, at each new
// word. The page hears of the reader's click a moment after it opened the box (`toggle`), and a
// word that came in between closed it again.
import type { Attachment } from 'svelte/attachments'

export const opens =
  (open: () => boolean): Attachment<HTMLDetailsElement> =>
  (box) => {
    box.open = open()
  }
