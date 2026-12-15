import { describe, expect, it } from 'vitest'
import type { MapPlace } from './convs.svelte'
import type { StyleSpecification } from 'maplibre-gl'
import {
  coordinatesText,
  firstView,
  kindText,
  layerLook,
  placesText,
  themedStyle,
  THEMES,
} from './map-style'

const place = (lon: number, lat: number, more: Partial<MapPlace> = {}): MapPlace => ({
  asked: 'x',
  name: 'x',
  lat,
  lon,
  ...more,
})

describe('layerLook', () => {
  const dark = THEMES.dark

  it('draws land, water and parks in the theme', () => {
    expect(layerLook({ id: 'background', type: 'background' }, dark)).toEqual({
      paint: { 'background-color': dark.land },
    })
    expect(layerLook({ id: 'water', type: 'fill', 'source-layer': 'water' }, dark)).toEqual({
      paint: { 'fill-color': dark.water, 'fill-opacity': 1 },
    })
    expect(layerLook({ id: 'landcover_wood', type: 'fill' }, dark)).toEqual({
      paint: { 'fill-color': dark.park, 'fill-opacity': 1 },
    })
  })

  it('tells roads, their casings, rails and borders apart', () => {
    const line = (id: string) => layerLook({ id, type: 'line' }, dark)
    expect(line('highway_motorway_inner')).toEqual({ paint: { 'line-color': dark.roadMajor } })
    expect(line('highway_major_casing')).toEqual({ paint: { 'line-color': dark.roadCase } })
    expect(line('railway')).toEqual({ paint: { 'line-color': dark.rail } })
    expect(line('boundary_country')).toEqual({ paint: { 'line-color': dark.boundary } })
    expect(line('highway_minor')).toEqual({ paint: { 'line-color': dark.road } })
  })

  it('hides 3D buildings and points of interest, and names places more strongly', () => {
    expect(layerLook({ id: 'building-3d', type: 'fill-extrusion' }, dark)).toEqual({ hidden: true })
    expect(layerLook({ id: 'poi_r1', type: 'symbol' }, dark)).toEqual({ hidden: true })
    expect(layerLook({ id: 'place_city', type: 'symbol' }, dark)).toEqual({
      paint: { 'text-color': dark.textStrong, 'text-halo-color': dark.halo, 'icon-opacity': 0 },
    })
  })
})

describe('themedStyle', () => {
  it('colours the layers it knows and hides the crowding ones, leaving the rest', () => {
    const style = {
      version: 8,
      sources: {},
      layers: [
        { id: 'background', type: 'background', paint: { 'background-color': '#fff' } },
        {
          id: 'water',
          type: 'fill',
          source: 'openmaptiles',
          'source-layer': 'water',
          paint: { 'fill-color': '#aad', 'fill-antialias': true },
        },
        {
          id: 'poi_r1',
          type: 'symbol',
          source: 'openmaptiles',
          layout: { 'text-field': '{name}' },
        },
      ],
    } as StyleSpecification
    const themed = themedStyle(style, 'light')
    expect(themed.layers).toEqual([
      { id: 'background', type: 'background', paint: { 'background-color': THEMES.light.land } },
      {
        id: 'water',
        type: 'fill',
        source: 'openmaptiles',
        'source-layer': 'water',
        paint: { 'fill-color': THEMES.light.water, 'fill-antialias': true, 'fill-opacity': 1 },
      },
      {
        id: 'poi_r1',
        type: 'symbol',
        source: 'openmaptiles',
        layout: { 'text-field': '{name}', visibility: 'none' },
      },
    ])
    // the style fetched is left as it was, for the other theme
    expect(style.layers[0]).toEqual({
      id: 'background',
      type: 'background',
      paint: { 'background-color': '#fff' },
    })
  })
})

describe('firstView', () => {
  it('shows one place whole, or as close as the model asked', () => {
    const kalmar = place(16.36, 56.66, { bounds: [16.25, 56.62, 16.42, 56.71] })
    expect(firstView([kalmar])).toEqual({
      bounds: [
        [16.25, 56.62],
        [16.42, 56.71],
      ],
      maxZoom: 15,
    })
    expect(firstView([kalmar], 9)).toEqual({ center: [16.36, 56.66], zoom: 9 })
    // a point with no extent
    expect(firstView([place(16.36, 56.66)])).toEqual({ center: [16.36, 56.66], zoom: 13 })
    expect(firstView([place(1, 2, { bounds: [1, 2, 1, 2] })])).toEqual({ center: [1, 2], zoom: 13 })
  })

  it('shows all of several places', () => {
    expect(firstView([place(16.36, 56.66), place(16.65, 56.75), place(16.35, 56.65)])).toEqual({
      bounds: [
        [16.35, 56.65],
        [16.65, 56.75],
      ],
      maxZoom: 13,
    })
    // all at one point
    expect(firstView([place(1, 2), place(1, 2)])).toEqual({ center: [1, 2], zoom: 13 })
  })
})

describe('the card words', () => {
  it('what a place is, and where', () => {
    expect(kindText('bus stop')).toBe('Bus stop')
    expect(coordinatesText(56.66344, 16.35668)).toBe('56.6634° N, 16.3567° E')
    expect(coordinatesText(-33.8688, -70.6693)).toBe('33.8688° S, 70.6693° W')
  })

  it('the places a list names', () => {
    expect(placesText([])).toBe('')
    expect(placesText(['Kalmar'])).toBe('Kalmar')
    expect(placesText(['Kalmar', 'Öland', 'Borgholm'])).toBe('Kalmar, Öland and Borgholm')
  })
})
