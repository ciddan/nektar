import { expect, test } from 'vitest'
import { boundedBy, countIn, numberIn, numberOr, wholeOr, wholeOrNone } from './numbers'

test('what is typed is a number, or nothing', () => {
  expect(numberIn('12')).toBe(12)
  expect(numberIn(' 1.25 ')).toBe(1.25)
  expect(numberIn('-3')).toBe(-3)
  expect(numberIn('0')).toBe(0)
  for (const odd of ['', '  ', 'ten', '5 minutes', 'Infinity', 'NaN'])
    expect(numberIn(odd)).toBeUndefined()
})

test('a count is a whole number above 0, and nothing is saved for anything else', () => {
  expect(countIn('1')).toBe(1)
  expect(countIn('500')).toBe(500)
  for (const odd of ['0', '-1', '2.5', '', 'ten']) expect(countIn(odd)).toBeUndefined()
})

test('a number that may be left out is none when it is empty, or not above 0', () => {
  expect(wholeOrNone('15')).toBe(15)
  expect(wholeOrNone('15.9')).toBe(15)
  for (const odd of ['', '0', '0.9', '-15', 'ten']) expect(wholeOrNone(odd)).toBeNull()
})

test('a number there always is stays as saved when none is typed', () => {
  expect(numberOr(1)('1.15')).toBe(1.15)
  expect(numberOr(1.5)('')).toBe(1.5)
  expect(wholeOr(8)('4')).toBe(4)
  expect(wholeOr(8)('4.7')).toBe(4)
  expect(wholeOr(8)('')).toBe(8)
  // 0 is a number too: whether it will do is the server's to say
  expect(numberOr(1)('0')).toBe(0)
  expect(wholeOr(8)('0')).toBe(0)
})

test('a bounded number is kept within its bounds, and is their default when it is none', () => {
  const read = boundedBy({ default: 16, least: 1, most: 64 })
  expect(read('3')).toBe(3)
  expect(read('0')).toBe(1)
  expect(read('900')).toBe(64)
  for (const odd of ['', '2.5', 'ten']) expect(read(odd)).toBe(16)
})
