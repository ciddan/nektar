import { expect, test } from 'vitest'
import { NEAR_END, mayCatchUp, readsElsewhere, type OpenChat, type Reader } from './chat-catch-up'

/** a saved chat the page is doing nothing with */
const idle: OpenChat = { messages: 4, loading: false, answering: false, queued: 0, unsaved: false }

test('a saved chat the page is idle in may be caught up', () => {
  expect(mayCatchUp(idle)).toBe(true)
})

test('a new chat has nothing on the server to catch up with', () => {
  expect(mayCatchUp({ ...idle, messages: 0 })).toBe(false)
})

test('a chat the page is at work on is left alone', () => {
  // each alone holds it back
  expect(mayCatchUp({ ...idle, loading: true })).toBe(false)
  expect(mayCatchUp({ ...idle, answering: true })).toBe(false)
  expect(mayCatchUp({ ...idle, queued: 1 })).toBe(false)
  expect(mayCatchUp({ ...idle, unsaved: true })).toBe(false)
})

/** at the end of a thread whose newest message is drawn, changing nothing */
const atEnd: Reader = { editing: false, atEnd: true, fromEnd: 0 }

test('a reader at the thread’s end is shown what arrives', () => {
  expect(readsElsewhere(atEnd)).toBe(false)
  // as near as the button back to the end allows
  expect(readsElsewhere({ ...atEnd, fromEnd: NEAR_END })).toBe(false)
})

test('a reader further up the thread, or changing a question, is left where they are', () => {
  expect(readsElsewhere({ ...atEnd, fromEnd: NEAR_END + 1 })).toBe(true)
  // back at older messages, the newest not drawn
  expect(readsElsewhere({ ...atEnd, atEnd: false })).toBe(true)
  expect(readsElsewhere({ ...atEnd, editing: true })).toBe(true)
})
