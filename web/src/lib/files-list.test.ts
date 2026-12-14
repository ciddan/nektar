import { describe, expect, test } from 'vitest'
import {
  byDay,
  chatsOf,
  dayLabel,
  displayName,
  filterCounts,
  hashesOf,
  originLabel,
  shownFiles,
  totalSize,
} from './files-list'
import type { FileChat, KeptFile } from './server-types'

const NOW = new Date(2026, 11, 13, 15, 0)
const at = (day: number, hour = 12) => new Date(2026, 11, day, hour).getTime()
const feeder: FileChat = { id: 'c1', title: 'Feeder poster ideas', message: 'm1' }
const fork: FileChat = { id: 'c2', title: 'Feeder poster ideas (fork)', message: 'm1' }
const weekend: FileChat = { id: 'c3', title: 'Weekend in Skåne', message: 'm9' }

const kept = (fields: Partial<KeptFile>): KeptFile => ({
  hash: 'h',
  also: [],
  name: 'file',
  mime: 'image/png',
  size: 100,
  picture: true,
  width: null,
  height: null,
  origin: 'uploaded',
  background: false,
  created: at(13),
  chats: [feeder],
  ...fields,
})

const dusk = kept({ hash: 'dusk', name: 'dusk.png', origin: 'comfyui', chats: [feeder, fork] })
const sketch = kept({ hash: 'sketch', name: 'sketch.jpg', also: ['sketch-original'], size: 900 })
const itinerary = kept({
  hash: 'itin',
  name: 'itinerary.md',
  mime: 'text/markdown',
  picture: false,
  origin: 'code',
  created: at(12),
  chats: [weekend],
})
const map = kept({
  hash: 'map',
  name: 'kalmar.png',
  origin: 'downloaded',
  url: 'https://example.com/kalmar.png',
  created: at(12),
  chats: [weekend],
})
const all = [dusk, sketch, itinerary]

describe('shownFiles', () => {
  test('filters by where the files came from', () => {
    expect(shownFiles(all, 'all', '')).toEqual(all)
    expect(shownFiles(all, 'uploaded', '')).toEqual([sketch])
    expect(shownFiles(all, 'generated', '')).toEqual([dusk, itinerary])
  })

  test('a file downloaded for code is neither uploaded nor generated', () => {
    const files = [...all, map]
    expect(shownFiles(files, 'downloaded', '')).toEqual([map])
    expect(shownFiles(files, 'generated', '')).toEqual([dusk, itinerary])
    expect(shownFiles(files, 'uploaded', '')).toEqual([sketch])
    expect(originLabel(map)).toBe('Downloaded')
  })

  test("finds a file by its name or its chat's title", () => {
    expect(shownFiles(all, 'all', 'SKETCH')).toEqual([sketch])
    expect(shownFiles(all, 'all', 'skåne')).toEqual([itinerary])
    expect(shownFiles(all, 'all', 'fork')).toEqual([dusk])
    expect(shownFiles(all, 'uploaded', 'skåne')).toEqual([])
  })
})

test('filterCounts counts what the search finds', () => {
  expect(filterCounts(all, '')).toEqual({ all: 3, uploaded: 1, generated: 2, downloaded: 0 })
  expect(filterCounts(all, 'feeder')).toEqual({ all: 2, uploaded: 1, generated: 1, downloaded: 0 })
  expect(filterCounts([...all, map], 'skåne')).toEqual({
    all: 2,
    uploaded: 0,
    generated: 1,
    downloaded: 1,
  })
})

describe('days', () => {
  test('are Today, Yesterday, then dates', () => {
    expect(dayLabel(at(13, 1), NOW)).toBe('Today')
    expect(dayLabel(at(12, 23), NOW)).toBe('Yesterday')
    expect(dayLabel(at(2), NOW)).toBe(
      new Date(at(2)).toLocaleDateString([], { day: 'numeric', month: 'long' }),
    )
    expect(dayLabel(new Date(2025, 0, 5).getTime(), NOW)).toContain('2025')
  })

  test('group the files in the order given', () => {
    expect(byDay(all, NOW)).toEqual([
      { label: 'Today', files: [dusk, sketch] },
      { label: 'Yesterday', files: [itinerary] },
    ])
  })
})

test("a picture the user attached goes with its original, and its original's size", () => {
  expect(hashesOf([sketch, dusk])).toEqual(['sketch', 'sketch-original', 'dusk'])
  expect(totalSize(all)).toBe(1100)
})

test('chatsOf names each chat once, with how many of the files it has', () => {
  expect(chatsOf([dusk, sketch, itinerary])).toEqual([
    { chat: feeder, count: 2 },
    { chat: fork, count: 1 },
    { chat: weekend, count: 1 },
  ])
})

test('a file no message named is called what it is', () => {
  expect(displayName(kept({ name: null }))).toBe('Picture')
  expect(displayName(kept({ name: null, picture: false }))).toBe('File')
  expect(displayName(dusk)).toBe('dusk.png')
  expect(all.map(originLabel)).toEqual(['ComfyUI', 'Uploaded', 'Code'])
})
