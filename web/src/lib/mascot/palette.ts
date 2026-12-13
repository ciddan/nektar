// The hummingbird's colours, by the letters its poses (poses.ts) use.

export type Palette = Record<string, string>

export const COLORS: Palette = {
  O: '#f2801f', // orange body
  C: '#fbefdc', // cream belly
  K: '#e2462f', // red crest and throat
  B: '#8a7262', // bill and legs
  W: '#ffffff', // eye white
  E: '#1d1a18', // pupil
  D: '#2f8a52', // green wing and tail
  L: '#7fd49a', // light wingtip
  G: '#8b92a0', // ground and pole
  R: '#5b57d6', // skateboard, book cover
  Y: '#f0a528', // wheels
}

/** On a server elsewhere he is blue, with a purple crest, so a window shows at a glance which
 * machine it talks to. His things turn orange, which the blue would swallow. The blue and the
 * purple keep 3:1 or more against both themes' backgrounds. */
export const REMOTE_COLORS: Palette = {
  ...COLORS,
  O: '#2f86eb', // blue body
  K: '#8e44d6', // purple crest and throat
  R: '#f2801f', // skateboard, book cover
}

/** The page is served to this machine from another one: the server marks it so
 * (crates/nektar-server/src/page.rs) when a reverse proxy forwards it. */
export const isRemote = () => document.documentElement.dataset.place === 'remote'

/** this page's bird */
export const pageColors = () => (isRemote() ? REMOTE_COLORS : COLORS)
