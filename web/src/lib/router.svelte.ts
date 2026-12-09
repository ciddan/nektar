// The views, named by the address's hash.
const VIEWS = ['chat', 'prompts', 'skills', 'models', 'monitor', 'settings'] as const
export type View = (typeof VIEWS)[number]

const fromHash = (): View => {
  const v = location.hash.slice(1) as View
  return VIEWS.includes(v) ? v : 'chat'
}

export const route = $state({ view: fromHash() })

export function go(view: View) {
  route.view = view
  if (location.hash !== '#' + view) history.replaceState(null, '', '#' + view)
}

addEventListener('hashchange', () => (route.view = fromHash()))
