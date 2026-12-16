import { describe, expect, test } from 'vitest'
import {
  marked,
  matchChats,
  recentFirst,
  recentOf,
  startAt,
  step,
  viewed,
  without,
} from './recent-chats'

interface Chat {
  id: string
  title: string
  path: string
}

const chat = (id: string, title: string, path = ''): Chat => ({ id, title, path })
const ids = (chats: { id: string }[]) => chats.map((c) => c.id)

describe('the chats last viewed', () => {
  test('a chat viewed goes first, once', () => {
    expect(viewed(['b', 'a'], 'c', 20)).toEqual(['c', 'b', 'a'])
    expect(viewed(['b', 'a', 'c'], 'a', 20)).toEqual(['a', 'b', 'c'])
  })

  test('no more are kept than the setting says', () => {
    expect(viewed(['b', 'c', 'd'], 'a', 3)).toEqual(['a', 'b', 'c'])
    // a smaller setting shortens the list at the next view
    expect(viewed(['a', 'b', 'c', 'd'], 'a', 2)).toEqual(['a', 'b'])
  })

  test('viewing the first again changes nothing, so nothing is saved', () => {
    const recent = ['a', 'b']
    expect(viewed(recent, 'a', 20)).toBe(recent)
  })

  test('chats put in the bin or deleted leave it', () => {
    expect(without(['a', 'b', 'c'], ['b'])).toEqual(['a', 'c'])
    const recent = ['a', 'b']
    expect(without(recent, ['x'])).toBe(recent)
  })

  test('only chats still listed are shown, in the order viewed', () => {
    const listed = [chat('a', 'A'), chat('b', 'B'), chat('c', 'C')]
    // gone: in the bin on another device
    expect(ids(recentOf(['c', 'gone', 'a'], listed))).toEqual(['c', 'a'])
  })

  test('the recent chats come first, then the others in the list’s order', () => {
    const listed = [chat('a', 'A'), chat('b', 'B'), chat('c', 'C'), chat('d', 'D')]
    expect(ids(recentFirst(['c', 'a'], listed))).toEqual(['c', 'a', 'b', 'd'])
  })
})

describe('the switcher', () => {
  const chats = [chat('open', 'Open'), chat('before', 'Before'), chat('older', 'Older')]

  test('starts on the chat viewed before the open one', () => {
    expect(startAt(chats, 'open', false)).toBe(1)
  })

  test('starts on the first when the open chat is new, so a tap goes back to it', () => {
    expect(startAt(chats.slice(1), 'new', false)).toBe(0)
    expect(startAt(chats.slice(1), null, false)).toBe(0)
  })

  test('starts on the last with Shift held', () => {
    expect(startAt(chats, 'open', true)).toBe(2)
  })

  test('moves round from the last to the first and back', () => {
    expect(step(1, 1, 3)).toBe(2)
    expect(step(2, 1, 3)).toBe(0)
    expect(step(0, -1, 3)).toBe(2)
    expect(step(0, 1, 0)).toBe(0)
  })
})

describe('the quick-open box', () => {
  const chats = [
    chat('soil', 'Soil pH for blueberries', 'Garden planner'),
    chat('notes', 'Garden notes for spring'),
    chat('hedge', 'Hedge for a windy garden', 'Travel / Gotland house'),
    chat('outline', 'Chapter 1 outline', 'Thesis / Chapter 1'),
    chat('bibtex', 'Citations in BibTeX', 'Thesis'),
  ]
  const match = (query: string) => ids(matchChats(chats, query, (c) => c.path))

  test('lists every chat, in the order given, with nothing typed', () => {
    expect(match('')).toEqual(ids(chats))
    expect(match('   ')).toEqual(ids(chats))
  })

  test('finds titles first, a word starting with it before one with it inside', () => {
    expect(match('gard')).toEqual(['notes', 'hedge', 'soil'])
    expect(match('arden')).toEqual(['notes', 'hedge', 'soil'])
  })

  test('finds chats by the names of the projects they are in, at any depth', () => {
    expect(match('thesis')).toEqual(['outline', 'bibtex'])
    expect(match('gotland')).toEqual(['hedge'])
  })

  test('ignores case', () => {
    expect(match('BIBTEX')).toEqual(['bibtex'])
  })

  test('finds nothing for what no title or project has', () => {
    expect(match('sourdough')).toEqual([])
  })

  test('marks the first place what is typed is found', () => {
    expect(marked('Garden notes', 'den')).toEqual([
      { text: 'Gar', match: false },
      { text: 'den', match: true },
      { text: ' notes', match: false },
    ])
    expect(marked('Garden', 'GAR')).toEqual([
      { text: 'Gar', match: true },
      { text: 'den', match: false },
    ])
    expect(marked('Garden', '')).toEqual([{ text: 'Garden', match: false }])
    expect(marked('Garden', 'x')).toEqual([{ text: 'Garden', match: false }])
  })
})
