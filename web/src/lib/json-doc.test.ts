import { describe, expect, it } from 'vitest'
import {
  blankLike,
  changes,
  keyPath,
  kindOf,
  shortText,
  typeFrom,
  validTopic,
  validType,
} from './json-doc'

describe('a document’s JSON', () => {
  it('says what kind each value is', () => {
    expect([kindOf('a'), kindOf(1), kindOf(true), kindOf([]), kindOf({}), kindOf(null)]).toEqual([
      'text',
      'number',
      'yes/no',
      'list',
      'group',
      'empty',
    ])
  })

  it('makes a blank of the same shape for a new document of the type', () => {
    expect(
      blankLike({
        look: 'red hair',
        strength: 0.8,
        outfits: [
          { name: 'suit', prompt: 'x' },
          { name: 'dress', prompt: 'y' },
        ],
        tags: [],
        on: true,
      }),
    ).toEqual({ look: '', strength: 0, outfits: [{ name: '', prompt: '' }], tags: [], on: false })
  })

  it('names a key in a path as a name or, when it isn’t one, in brackets', () => {
    expect(keyPath('look')).toBe('.look')
    expect(keyPath('two words')).toBe('["two words"]')
  })

  it('lists the changes between two versions by path', () => {
    const before = {
      look: 'red hair',
      outfits: [{ name: 'suit' }, { name: 'dress' }],
      gone: 1,
      'two words': 'a',
    }
    const after = {
      look: 'blue hair',
      outfits: [{ name: 'suit' }],
      'two words': 'a',
      added: { x: 1 },
    }
    expect(changes(before, after)).toEqual([
      { path: '$.look', kind: 'changed', before: 'red hair', after: 'blue hair' },
      { path: '$.outfits[1]', kind: 'removed', before: { name: 'dress' } },
      { path: '$.gone', kind: 'removed', before: 1 },
      { path: '$.added', kind: 'added', after: { x: 1 } },
    ])
    expect(changes(before, before)).toEqual([])
    expect(changes({ a: [1] }, { a: '1' })).toEqual([
      { path: '$.a', kind: 'changed', before: [1], after: '1' },
    ])
  })

  it('shows a value in a line, cut', () => {
    expect(shortText('plain')).toBe('plain')
    expect(shortText({ a: 1 })).toBe('{"a":1}')
    expect(shortText('x'.repeat(10), 5)).toBe('xxxx…')
  })

  it('makes a type of what was typed, and checks types and topics as the store does', () => {
    expect(typeFrom(' Character Bible! ')).toBe('character_bible')
    expect(validType('character_bible')).toBe(true)
    expect(validType('1st')).toBe(false)
    expect(validType('x'.repeat(41))).toBe(false)
    expect(validTopic('Mustang GT (1968)')).toBe(true)
    expect(validTopic('語'.repeat(66))).toBe(true)
    // 67 characters, but 201 bytes: longer than the sandbox keeps a folder's name
    for (const topic of [
      '',
      ' padded',
      '.hidden',
      'a/b',
      'a\\b',
      'tab\there',
      'x'.repeat(101),
      '語'.repeat(67),
    ])
      expect(validTopic(topic), topic).toBe(false)
  })
})
