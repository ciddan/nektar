// The map in a reply (MapStep.svelte): OpenFreeMap's vector tiles in its `positron` style,
// recoloured layer by layer to the app's two themes (land, water, roads and labels in its
// greys; the accent is left for the pins), where the map first looks, and how a place's card
// words what it is and where.
import type { LngLatBoundsLike, StyleSpecification } from 'maplibre-gl'
import type { MapPlace } from './convs.svelte'

/** The style the map starts from, which the page fetches from OpenFreeMap with its tiles. */
export const STYLE_URL = 'https://tiles.openfreemap.org/styles/positron'

/** The map library and its stylesheet, loaded only when a reply has a map. */
export async function loadMapLibre() {
  const [lib] = await Promise.all([
    import('maplibre-gl'),
    import('maplibre-gl/dist/maplibre-gl.css'),
  ])
  return lib
}

/** A theme's colours for the map. */
export interface MapColours {
  land: string
  water: string
  waterLine: string
  park: string
  landuse: string
  building: string
  road: string
  roadMajor: string
  roadCase: string
  rail: string
  boundary: string
  text: string
  textStrong: string
  halo: string
  waterText: string
}

/** The map's colours in each of the app's themes, from its tokens (tokens.css). */
export const THEMES: Record<'dark' | 'light', MapColours> = {
  dark: {
    land: '#1e2129',
    water: '#0c131c',
    waterLine: '#16283a',
    park: '#1e2722',
    landuse: '#20232b',
    building: '#23272f',
    road: '#2f3540',
    roadMajor: '#3b4250',
    roadCase: '#191c23',
    rail: '#2a2f39',
    boundary: '#4a5160',
    text: '#8b92a0',
    textStrong: '#c3c8d2',
    halo: '#111318',
    waterText: '#4f6a85',
  },
  light: {
    land: '#f3f4f7',
    water: '#cfe0ee',
    waterLine: '#b9d0e4',
    park: '#e3ecdf',
    landuse: '#eceef2',
    building: '#e4e7ed',
    road: '#ffffff',
    roadMajor: '#ffffff',
    roadCase: '#d8dce4',
    rail: '#d0d4dc',
    boundary: '#b3b9c4',
    text: '#5f6673',
    textStrong: '#323843',
    halo: '#f5f6f8',
    waterText: '#5d86a8',
  },
}

/** A layer of the style, as much of it as its look is chosen by. */
export interface StyleLayer {
  id: string
  type: string
  'source-layer'?: string
}

/** How a layer is drawn in a theme: the paint it's given, or hidden (3D buildings, points of
 * interest and house numbers, which crowd a map that shows where something is). */
export type LayerLook =
  | { hidden: true }
  | { hidden?: false; paint: Record<string, string | number> }

/** How the style's layer is drawn in a theme's colours `t`. */
export function layerLook(layer: StyleLayer, t: MapColours): LayerLook {
  const { id, type } = layer
  const source = layer['source-layer'] ?? ''
  const is = (...words: string[]) => words.some((w) => id.includes(w) || source === w)
  switch (type) {
    case 'background':
      return { paint: { 'background-color': t.land } }
    case 'fill': {
      const colour = is('water')
        ? t.water
        : is('park', 'wood', 'grass')
          ? t.park
          : is('building')
            ? t.building
            : t.landuse
      return { paint: { 'fill-color': colour, 'fill-opacity': 1 } }
    }
    case 'fill-extrusion':
      return { hidden: true }
    case 'line': {
      const colour = is('waterway', 'water')
        ? t.waterLine
        : is('boundary', 'admin')
          ? t.boundary
          : is('rail')
            ? t.rail
            : is('casing')
              ? t.roadCase
              : is('motorway', 'trunk', 'primary', 'major')
                ? t.roadMajor
                : t.road
      return { paint: { 'line-color': colour } }
    }
    case 'symbol': {
      if (is('poi', 'housenum')) return { hidden: true }
      const colour = is('water_name', 'water')
        ? t.waterText
        : is('city', 'place')
          ? t.textStrong
          : t.text
      return { paint: { 'text-color': colour, 'text-halo-color': t.halo, 'icon-opacity': 0 } }
    }
    default:
      return { paint: {} }
  }
}

/** The style as OpenFreeMap has it, fetched once for all the maps of the page. */
let fetched: Promise<StyleSpecification> | undefined

/** OpenFreeMap's style, as it is: fetched again after a failure. */
export function baseStyle(): Promise<StyleSpecification> {
  fetched ??= fetch(STYLE_URL).then((response) => {
    if (!response.ok) throw new Error(`the map's style: ${response.status}`)
    return response.json() as Promise<StyleSpecification>
  })
  fetched.catch(() => (fetched = undefined))
  return fetched
}

/** The style in a theme's colours, each layer as `layerLook` has it: so the map is drawn in
 * the theme from the first tile, and a change of theme is only a change of paint. */
export function themedStyle(
  style: StyleSpecification,
  theme: 'dark' | 'light',
): StyleSpecification {
  const t = THEMES[theme]
  const layers = style.layers.map((layer) => {
    const look = layerLook(layer, t)
    if (look.hidden) return { ...layer, layout: { ...layer.layout, visibility: 'none' } }
    return { ...layer, paint: { ...('paint' in layer ? layer.paint : {}), ...look.paint } }
  })
  return { ...style, layers: layers as StyleSpecification['layers'] }
}

/** Where a map first looks: a place's whole extent, all the places, or around a point. */
export type MapView =
  | { bounds: LngLatBoundsLike; maxZoom: number }
  | { center: [number, number]; zoom: number }

/** How close a map shows a point with no extent of its own. */
const POINT_ZOOM = 13

/** Where a map of `places` first looks; for one place, as close as the model asked (`zoom`). */
export function firstView(places: MapPlace[], zoom?: number): MapView {
  const [first] = places
  if (!first) return { center: [0, 20], zoom: 1 }
  if (places.length === 1) {
    if (zoom != null) return { center: [first.lon, first.lat], zoom }
    const b = first.bounds
    if (b && (b[0] !== b[2] || b[1] !== b[3]))
      return {
        bounds: [
          [b[0], b[1]],
          [b[2], b[3]],
        ],
        maxZoom: 15,
      }
    return { center: [first.lon, first.lat], zoom: POINT_ZOOM }
  }
  const lons = places.map((p) => p.lon)
  const lats = places.map((p) => p.lat)
  const [west, east] = [Math.min(...lons), Math.max(...lons)]
  const [south, north] = [Math.min(...lats), Math.max(...lats)]
  if (west === east && south === north) return { center: [west, south], zoom: POINT_ZOOM }
  return {
    bounds: [
      [west, south],
      [east, north],
    ],
    maxZoom: POINT_ZOOM,
  }
}

/** What a place is, as its card's tag says it: "Castle", "Bus stop". */
export const kindText = (kind: string) => kind.charAt(0).toUpperCase() + kind.slice(1)

/** Where a place is, as its card says: "56.6634° N, 16.3567° E". */
export function coordinatesText(lat: number, lon: number) {
  const ns = lat < 0 ? 'S' : 'N'
  const ew = lon < 0 ? 'W' : 'E'
  return `${Math.abs(lat).toFixed(4)}° ${ns}, ${Math.abs(lon).toFixed(4)}° ${ew}`
}

/** The places a list names, for a line: "Kalmar, Öland and Borgholm". */
export function placesText(names: string[]) {
  if (names.length <= 1) return names[0] ?? ''
  return `${names.slice(0, -1).join(', ')} and ${names.at(-1)}`
}
