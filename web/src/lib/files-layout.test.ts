import { expect, test } from 'vitest'
import {
  GALLERY_DAY_HEIGHT,
  GALLERY_GAP,
  LIST_DAY_HEIGHT,
  ROW_HEIGHT,
  galleryLayout,
  listLayout,
  type Placed,
  within,
} from './files-layout'
import type { KeptFile } from './server-types'

const file = (hash: string, fields: Partial<KeptFile> = {}): KeptFile => ({
  hash,
  also: [],
  name: hash,
  mime: 'image/png',
  size: 1,
  picture: true,
  width: 100,
  height: 100,
  origin: 'uploaded',
  background: false,
  created: 0,
  chats: [],
  ...fields,
})

const days = [
  { label: 'Today', files: [file('a'), file('b'), file('c')] },
  { label: 'Yesterday', files: [file('d')] },
]

/** Where each goes, by its key. */
const places = (placed: Placed[]) =>
  Object.fromEntries(placed.map((p) => [p.key, [p.left ?? 0, p.top, p.width ?? 0, p.height]]))

test('the list puts each row under the one before, under its day', () => {
  const layout = listLayout(days)
  expect(layout.placed.map((p) => p.key)).toEqual([
    'day:Today',
    'a',
    'b',
    'c',
    'day:Yesterday',
    'd',
  ])
  const at = places(layout.placed)
  expect(at['a']![1]).toBe(LIST_DAY_HEIGHT)
  expect(at['c']![1]).toBe(LIST_DAY_HEIGHT + 2 * ROW_HEIGHT)
  expect(at['day:Yesterday']![1]).toBe(LIST_DAY_HEIGHT + 3 * ROW_HEIGHT)
  expect(layout.height).toBe(2 * LIST_DAY_HEIGHT + 4 * ROW_HEIGHT)
  expect(listLayout([]).height).toBe(0)
})

test('the gallery puts each tile in the shortest column, and a day under the tallest', () => {
  // two columns 100 wide; a long strip, kept 2.4 times as tall as wide, then two squares
  const tall = file('tall', { width: 100, height: 300 })
  const layout = galleryLayout(
    [{ label: 'Today', files: [tall, file('a'), file('b')] }, days[1]!],
    200 + GALLERY_GAP,
    100,
  )
  const at = places(layout.placed)
  const top = GALLERY_DAY_HEIGHT
  expect(at['tall']).toEqual([0, top, 100, 240])
  expect(at['a']).toEqual([100 + GALLERY_GAP, top, 100, 100])
  expect(at['b']).toEqual([100 + GALLERY_GAP, top + 100 + GALLERY_GAP, 100, 100])
  // the next day starts under the tall one, the taller column
  const tomorrow = top + 240 + GALLERY_GAP
  expect(at['day:Yesterday']![1]).toBe(tomorrow)
  expect(at['d']).toEqual([0, tomorrow + GALLERY_DAY_HEIGHT, 100, 100])
  expect(layout.height).toBe(tomorrow + GALLERY_DAY_HEIGHT + 100 + GALLERY_GAP)
})

test('a file not a picture is a card, and the tiles follow the gallery’s width', () => {
  const card = file('notes', { picture: false, mime: 'text/markdown' })
  const narrow = places(galleryLayout([{ label: 'Today', files: [card] }], 208, 100).placed)
  expect(narrow['notes']![3]).toBeCloseTo(80)
  const wide = places(galleryLayout([{ label: 'Today', files: [card] }], 424, 100).placed)
  expect(wide['notes']![2]).toBe(100)
})

test('only what is within the part asked for is drawn', () => {
  const layout = listLayout(days)
  const keys = (from: number, to: number) => within(layout, from, to).map((p) => p.key)
  expect(keys(0, 1)).toEqual(['day:Today'])
  expect(keys(LIST_DAY_HEIGHT + ROW_HEIGHT, LIST_DAY_HEIGHT + 2 * ROW_HEIGHT)).toEqual(['b'])
  expect(keys(LIST_DAY_HEIGHT + ROW_HEIGHT - 1, LIST_DAY_HEIGHT + 2 * ROW_HEIGHT + 1)).toEqual([
    'a',
    'b',
    'c',
  ])
  expect(keys(-500, 0)).toEqual([])
  expect(keys(layout.height, layout.height + 500)).toEqual([])
})
