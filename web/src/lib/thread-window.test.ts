import { describe, expect, test, vi } from 'vitest'
import { BATCH, FIRST, MOST, ThreadWindow, nextStep, type Placed } from './thread-window.svelte'

vi.mock('./convs.svelte', () => ({ store: { cur: null } }))

describe('the drawn messages', () => {
  test('a chat opens with its newest drawn, and draws what comes after them', () => {
    const drawn = new ThreadWindow()
    // a chat not opened yet: its newest
    expect(drawn.range('long', 600)).toEqual([600 - FIRST, 600])
    drawn.showEnd('long', 600)
    expect(drawn.range('long', 600)).toEqual([600 - FIRST, 600])
    expect(drawn.atEnd('long', 600)).toBe(true)
    // a question and its reply come
    expect(drawn.range('long', 602)).toEqual([600 - FIRST, 602])
    // another chat opens with its own newest, not this one's run
    expect(drawn.range('short', 5)).toEqual([0, 5])
  })

  test('older ones come a batch at a time, down to the first', () => {
    const drawn = new ThreadWindow()
    drawn.showEnd('long', 30)
    expect(drawn.older()).toBe(true)
    expect(drawn.range('long', 30)).toEqual([30 - FIRST - BATCH, 30])
    expect(drawn.older()).toBe(true)
    expect(drawn.range('long', 30)).toEqual([0, 30])
    expect(drawn.older()).toBe(false)
  })

  test('a jump draws the message with a few before it, and newer ones come up to the newest', () => {
    const drawn = new ThreadWindow()
    drawn.showEnd('long', 600)
    drawn.showAround('long', 100, 600)
    const [start, end] = drawn.range('long', 600)
    expect(start).toBeLessThan(100)
    expect(end).toBeGreaterThan(100)
    expect(end - start).toBe(FIRST)
    expect(drawn.atEnd('long', 600)).toBe(false)
    while (drawn.newer(600));
    expect(drawn.range('long', 600)).toEqual([start, 600])
    expect(drawn.atEnd('long', 600)).toBe(true)
    // and what comes after the newest is drawn too
    expect(drawn.range('long', 601)).toEqual([start, 601])
  })

  test('a jump near the end draws up to the newest', () => {
    const drawn = new ThreadWindow()
    drawn.showAround('long', 598, 600)
    expect(drawn.range('long', 600)).toEqual([600 - FIRST, 600])
    expect(drawn.atEnd('long', 600)).toBe(true)
  })

  test('drawn ones go from either end', () => {
    const drawn = new ThreadWindow()
    drawn.showAround('long', 100, 600)
    const [start, end] = drawn.range('long', 600)
    drawn.dropFirst(3)
    drawn.dropLast(2, 600)
    expect(drawn.range('long', 600)).toEqual([start + 3, end - 2])
  })

  test('a chat become shorter than where the run starts draws its newest', () => {
    // another branch shown, shorter than the one read
    const drawn = new ThreadWindow()
    drawn.showAround('long', 100, 600)
    expect(drawn.range('long', 90)).toEqual([90 - FIRST, 90])
  })
})

/** `count` messages `tall` pixels high, from the top of the thread */
const stacked = (count: number, tall: number): Placed[] =>
  Array.from({ length: count }, (_, k) => ({ top: k * tall, bottom: (k + 1) * tall }))

describe('what is drawn next', () => {
  const height = 800
  const both = { older: true, newer: true }

  test('near the top of what is drawn, older ones; near its bottom, newer ones', () => {
    const drawn = stacked(20, 500)
    const total = 20 * 500
    expect(nextStep({ top: 0, height, total }, drawn, both)).toBe('older')
    expect(nextStep({ top: total - height, height, total }, drawn, both)).toBe('newer')
    expect(nextStep({ top: total / 2, height, total }, drawn, both)).toBeNull()
  })

  test('nothing more where there is none', () => {
    const drawn = stacked(20, 500)
    const none = { older: false, newer: false }
    expect(nextStep({ top: 0, height, total: 10_000 }, drawn, none)).toBeNull()
    expect(nextStep({ top: 9_200, height, total: 10_000 }, drawn, none)).toBeNull()
  })

  test('past the most, those far below go when the reader is up, and far above when down', () => {
    const drawn = stacked(MOST + 5, 500)
    const total = (MOST + 5) * 500
    const none = { older: false, newer: false }
    expect(nextStep({ top: 0, height, total }, drawn, none)).toEqual({ dropLast: 5 })
    expect(nextStep({ top: total - height, height, total }, drawn, none)).toEqual({ dropFirst: 5 })
  })

  test('none go that are near the screen, however many are drawn', () => {
    // a few tall messages around the screen, the rest short: what is over goes from the far end
    const drawn = stacked(MOST + 5, 30)
    const total = (MOST + 5) * 30
    expect(nextStep({ top: 0, height, total }, drawn, { older: false, newer: false })).toBeNull()
  })

  test('once gone, what is left is not near enough to draw it again', () => {
    const drawn = stacked(MOST + 5, 500)
    const total = (MOST + 5) * 500
    const top = total - height
    const step = nextStep({ top, height, total }, drawn, { older: false, newer: false })
    expect(step).toEqual({ dropFirst: 5 })
    // the thread keeps the screen in place as they go: it is 5 messages less far down
    const left = stacked(MOST, 500)
    expect(nextStep({ top: top - 5 * 500, height, total: total - 5 * 500 }, left, both)).not.toBe(
      'older',
    )
  })
})
