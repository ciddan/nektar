import { describe, expect, test } from 'vitest'
import { matchEmoji, parseEmoji } from './emoji'
import { EMOJI_LINES } from './emoji-data'
import { nameWords, ranked, replaceTrigger, triggerAt } from './pickers'
import { matchChoices, normalizedAlias, validAlias, type Choice } from './shortcuts.svelte'

const choice = (target: string, name: string, alias: string | null): Choice => ({
  target,
  name,
  alias,
  icon: 'spark2',
})

/** the trigger at the end of `text`, as when the caret is there */
const atEnd = (text: string, mark: ':' | '/') => triggerAt(text, text.length, mark)

describe('when a picker opens', () => {
  test('a : and a shortcode, at the start or after a space or a new line', () => {
    expect(atEnd(':sm', ':')).toEqual({ start: 0, end: 3, query: 'sm' })
    expect(atEnd('so good :sm', ':')).toEqual({ start: 8, end: 11, query: 'sm' })
    expect(atEnd('first line\n:+1', ':')).toEqual({ start: 11, end: 14, query: '+1' })
    expect(atEnd('done\t:tada', ':')?.query).toBe('tada')
  })

  test('one character after the mark is enough', () => {
    expect(atEnd(':s', ':')?.query).toBe('s')
    expect(atEnd('/w', '/')?.query).toBe('w')
  })

  test('not on the mark alone, nor once a space ends the word', () => {
    expect(atEnd(':', ':')).toBeNull()
    expect(atEnd('/', '/')).toBeNull()
    expect(atEnd(':smile ', ':')).toBeNull()
    expect(atEnd('/web ', '/')).toBeNull()
  })

  test('not inside a word: a time, an address, a path, and/or', () => {
    expect(atEnd('at 12:30', ':')).toBeNull()
    expect(atEnd('see http://', ':')).toBeNull()
    expect(atEnd('see http://example', '/')).toBeNull()
    expect(atEnd('see https://example.com/path', '/')).toBeNull()
    expect(atEnd('and/or', '/')).toBeNull()
    expect(atEnd('word:sm', ':')).toBeNull()
  })

  test('smileys stay smileys: an upper-case letter, a - or a ) after the :', () => {
    expect(atEnd('nice :D', ':')).toBeNull()
    expect(atEnd('nice :P', ':')).toBeNull()
    expect(atEnd('nice :-', ':')).toBeNull()
    expect(atEnd('nice :)', ':')).toBeNull()
  })

  test('a shortcut is typed in either case', () => {
    expect(atEnd('/Us', '/')?.query).toBe('Us')
  })

  test('with the caret inside the word, the word goes on past it', () => {
    expect(triggerAt(':smile and more', 3, ':')).toEqual({ start: 0, end: 6, query: 'sm' })
    expect(triggerAt('/web', 2, '/')).toEqual({ start: 0, end: 4, query: 'w' })
  })

  test('the caret before the mark, or the first character, opens nothing', () => {
    expect(triggerAt('hi :smile', 3, ':')).toBeNull()
    expect(triggerAt('hi :smile', 4, ':')).toBeNull()
  })
})

describe('what a pick puts in its place', () => {
  test('an emoji takes the place of the : and its word, the caret after it', () => {
    const text = 'so good :sm'
    expect(replaceTrigger(text, atEnd(text, ':')!, '😄')).toEqual({ text: 'so good 😄', caret: 10 })
    const inside = ':smi and more'
    expect(replaceTrigger(inside, triggerAt(inside, 2, ':')!, '😄')).toEqual({
      text: '😄 and more',
      caret: 2,
    })
  })

  test('a shortcut goes, with a space after it', () => {
    expect(replaceTrigger('/web', atEnd('/web', '/')!, '')).toEqual({ text: '', caret: 0 })
    const text = 'look up /we the news'
    expect(replaceTrigger(text, triggerAt(text, 11, '/')!, '')).toEqual({
      text: 'look up the news',
      caret: 8,
    })
  })
})

describe('matching', () => {
  const emoji = parseEmoji(EMOJI_LINES)

  test('the emoji data: each line an emoji, its shortcode and its name', () => {
    expect(emoji.length).toBeGreaterThan(1500)
    expect(emoji.find((e) => e.code === 'smile')).toEqual({
      char: '😄',
      code: 'smile',
      name: 'grinning face with smiling eyes',
    })
    // drawn as an emoji, not as text
    expect(emoji.find((e) => e.code === 'heart')?.char).toBe('❤️')
    const codes = emoji.map((e) => e.code)
    expect(new Set(codes).size).toBe(codes.length)
    expect(codes.every((code) => /^[a-z0-9_+-]+$/.test(code))).toBe(true)
  })

  test('shortcodes the query starts come first, in Unicode order, then those it is inside', () => {
    const codes = matchEmoji(emoji, 'sm').map((e) => e.code)
    expect(codes.slice(0, 7)).toEqual([
      'smiley',
      'smile',
      'smiling_face_with_three_hearts',
      'smirk',
      'smiling_imp',
      'smiley_cat',
      'smile_cat',
    ])
    const firstInside = codes.findIndex((code) => !code.startsWith('sm'))
    expect(codes[firstInside]).toBe('sweat_smile')
    expect(codes.slice(firstInside).every((code) => code.includes('sm'))).toBe(true)
  })

  test('the query matches in any case; nothing matches nothing', () => {
    expect(matchEmoji(emoji, 'TADA').map((e) => e.char)).toEqual(['🎉'])
    expect(matchEmoji(emoji, 'zzzzq')).toEqual([])
  })

  test('ranked keeps the order given within starts and insides', () => {
    const words = ['banana', 'apple', 'pineapple', 'apricot']
    expect(ranked(words, 'ap', (w) => [w])).toEqual(['apple', 'apricot', 'pineapple'])
  })

  test('a name is matched by the start of any of its words', () => {
    expect(nameWords(' Technical  writing ')).toEqual(['Technical', 'writing'])
  })

  const all = [
    choice('menu:web', 'Web search', 'web'),
    choice('menu:image', 'Attach an image', 'image'),
    choice('upscale', 'Upscale', 'us'),
    choice('writing', 'Technical writing', null),
    choice('house', 'House style', 'hs'),
  ]
  const targets = (query: string) => matchChoices(all, query).map((c) => c.target)

  test('a shortcut or name the query starts comes first', () => {
    expect(targets('us')).toEqual(['upscale', 'house'])
    expect(targets('w')).toEqual(['menu:web', 'writing'])
    expect(targets('wri')).toEqual(['writing'])
    expect(targets('IMA')).toEqual(['menu:image'])
    expect(targets('style')).toEqual(['house'])
    expect(targets('nothing')).toEqual([])
  })
})

describe('shortcuts as they are kept', () => {
  test('in lower case, without the / they are typed after', () => {
    expect(normalizedAlias(' /UpScale ')).toBe('upscale')
    expect(normalizedAlias('')).toBe('')
  })

  test('one word of letters, digits, - and _', () => {
    for (const ok of ['web', 'us', '4k', 'up-scale', 'a_b', 'x'.repeat(32)])
      expect(validAlias(ok), ok).toBe(true)
    for (const bad of ['', 'two words', '-up', '_up', 'up!', 'ü', 'x'.repeat(33)])
      expect(validAlias(bad), bad).toBe(false)
  })
})
