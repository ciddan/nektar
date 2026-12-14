import { expect, test } from 'vitest'
import { columnCount, heightFor, intoColumns } from './masonry'
import type { KeptFile } from './server-types'

const file = (fields: Partial<KeptFile>): KeptFile => ({
  hash: 'h',
  also: [],
  name: 'f',
  mime: 'image/png',
  size: 1,
  picture: true,
  width: null,
  height: null,
  origin: 'uploaded',
  background: false,
  created: 0,
  chats: [],
  ...fields,
})

test('as many columns fit as are about a tile wide, two at least', () => {
  expect(columnCount(940, 180, 8)).toBe(5)
  expect(columnCount(343, 120, 8)).toBe(3)
  expect(columnCount(343, 260, 8)).toBe(2)
  expect(columnCount(0, 180, 8)).toBe(2)
})

test('a picture keeps its shape, within reason; another file is a card', () => {
  expect(heightFor(file({ width: 300, height: 200 }))).toBeCloseTo(2 / 3)
  expect(heightFor(file({ width: 100, height: 1000 }))).toBe(2.4)
  expect(heightFor(file({ width: 1000, height: 100 }))).toBe(0.4)
  expect(heightFor(file({}))).toBe(1)
  expect(heightFor(file({ picture: false }))).toBe(0.8)
})

test('each tile goes in the shortest column so far, the leftmost of equal ones', () => {
  expect(intoColumns([1, 1, 1, 1], 3)).toEqual([[0, 3], [1], [2]])
  // a tall first picture: the next ones fill the others
  expect(intoColumns([2, 0.5, 0.5, 0.5, 0.5], 2)).toEqual([[0], [1, 2, 3, 4]])
  expect(intoColumns([], 3)).toEqual([[], [], []])
})
