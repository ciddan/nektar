// The views, named by the address's hash (#chat, #monitor, #settings).
export type View = 'chat' | 'monitor' | 'settings'

const VIEWS: View[] = ['chat', 'monitor', 'settings']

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
