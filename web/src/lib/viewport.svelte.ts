// A phone's width. Below it the conversation list covers the page instead of pushing it aside,
// and the top bar keeps only the title and one button for the chat's settings.
const NARROW = matchMedia('(max-width: 700px)')

export const viewport = $state({ narrow: NARROW.matches })

NARROW.addEventListener('change', () => (viewport.narrow = NARROW.matches))
