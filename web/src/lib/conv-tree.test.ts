import { describe, expect, test } from 'vitest'
import {
  branchQuestion,
  dropMessage,
  fromStored,
  place,
  setReplyAside,
  showThrough,
  siblingsByParent,
} from './conv-tree'
import type { Conv, Msg, StoredConv } from './conv-types'

let clock = 0
const message = (id: string, parent: string | null, more: Partial<Msg> = {}): Msg => ({
  id,
  parent,
  created: ++clock,
  role: id.startsWith('q') ? 'user' : 'assistant',
  content: id,
  ...more,
})

/** A question answered twice, the second answer followed by a question and its answer:
 *  q1 ─ a1
 *     └ a2 ─ q2 ─ a3 */
const messages = () => [
  message('q1', null),
  message('a1', 'q1'),
  message('a2', 'q1'),
  message('q2', 'a2'),
  message('a3', 'q2'),
]

const stored = (all: Msg[], leaf?: string | null): StoredConv => ({
  id: 'c',
  title: 'Chat',
  created: 1,
  updated: 1,
  promptId: null,
  leaf,
  messages: all,
})

const open = (leaf?: string | null, all = messages()): Conv => fromStored(stored(all, leaf))
const ids = (list: Msg[]) => list.map((m) => m.id)
const shown = (conv: Conv) => ids(conv.messages)
const beside = (conv: Conv) => ids(conv.branches)
const get = (conv: Conv, id: string) =>
  [...conv.messages, ...conv.branches].find((m) => m.id === id) as Msg

describe('a conversation opened', () => {
  test('shows the branch to its leaf, and keeps the others beside it', () => {
    const conv = open('a3')
    expect(shown(conv)).toEqual(['q1', 'a2', 'q2', 'a3'])
    expect(beside(conv)).toEqual(['a1'])
    expect(shown(open('a1'))).toEqual(['q1', 'a1'])
  })

  test('shows the branch to its newest message without a leaf, or with one that is gone', () => {
    for (const leaf of [undefined, null, 'gone'])
      expect(shown(open(leaf))).toEqual(['q1', 'a2', 'q2', 'a3'])
    // the last of those saved in the same moment
    const same = [message('q1', null, { created: 5 }), message('q9', null, { created: 5 })]
    expect(shown(open(null, same))).toEqual(['q9'])
    expect(shown(open(null, []))).toEqual([])
  })

  test('starts where a message before is missing, and never goes round in circles', () => {
    expect(shown(open('q2', [message('q2', 'gone')]))).toEqual(['q2'])
    const round = [message('q1', 'a1'), message('a1', 'q1')]
    expect(shown(open('a1', round))).toEqual(['q1', 'a1'])
  })
})

test('a branch shown goes on to the newest message after the one chosen', () => {
  const conv = open('a1')
  showThrough(conv, get(conv, 'a2'))
  expect(shown(conv)).toEqual(['q1', 'a2', 'q2', 'a3'])
  // one that nothing follows ends it
  showThrough(conv, get(conv, 'a1'))
  expect(shown(conv)).toEqual(['q1', 'a1'])
  expect(beside(conv)).toEqual(['a2', 'q2', 'a3'])
})

describe('a message deleted', () => {
  test('is followed no more: those after it follow the one before it', () => {
    const conv = open('a3')
    expect(dropMessage(conv, get(conv, 'a2'))).toBe(true)
    expect(shown(conv)).toEqual(['q1', 'q2', 'a3'])
    expect(get(conv, 'q2').parent).toBe('q1')
    expect(beside(conv)).toEqual(['a1'])
  })

  test('at the end of the shown branch, ends it at the one before', () => {
    const conv = open('a3')
    dropMessage(conv, get(conv, 'a3'))
    expect(shown(conv)).toEqual(['q1', 'a2', 'q2'])
  })

  test('on another branch leaves the shown one as it is', () => {
    const conv = open('a3')
    dropMessage(conv, get(conv, 'a1'))
    expect(shown(conv)).toEqual(['q1', 'a2', 'q2', 'a3'])
    expect(beside(conv)).toEqual([])
  })

  test('first in its branch, leaves each message after it a first one', () => {
    const conv = open('a3')
    dropMessage(conv, get(conv, 'q1'))
    expect(shown(conv)).toEqual(['a2', 'q2', 'a3'])
    expect([get(conv, 'a1').parent, get(conv, 'a2').parent]).toEqual([null, null])
  })

  test('alone on the shown branch, shows the newest of what is left', () => {
    const conv = open('q3', [...messages(), message('q3', null)])
    dropMessage(conv, get(conv, 'q3'))
    expect(shown(conv)).toEqual(['q1', 'a2', 'q2', 'a3'])
  })

  test('hands its summary of what came before to those after it that have none', () => {
    const conv = open('a3', [
      message('q1', null),
      message('a1', 'q1', { summary: 'before a1' }),
      message('q2', 'a1'),
      message('q3', 'a1', { summary: 'its own' }),
    ])
    dropMessage(conv, get(conv, 'a1'))
    expect(get(conv, 'q2').summary).toBe('before a1')
    expect(get(conv, 'q3').summary).toBe('its own')
  })

  test('twice, is not there the second time', () => {
    const conv = open('a3')
    const m = get(conv, 'a3')
    dropMessage(conv, m)
    expect(dropMessage(conv, m)).toBe(false)
    expect(shown(conv)).toEqual(['q1', 'a2', 'q2'])
  })
})

describe('a question edited into a branch', () => {
  test('goes beside the old one, whose messages become another branch', () => {
    const conv = open('a3')
    const q2 = get(conv, 'q2')
    Object.assign(q2, { images: ['h1'], summary: 'so far' })
    const question = branchQuestion(conv, q2, 'asked again') as Msg
    expect(shown(conv)).toEqual(['q1', 'a2', question.id])
    expect(question).toMatchObject({
      role: 'user',
      parent: 'a2',
      content: 'asked again',
      images: ['h1'],
      summary: 'so far',
    })
    expect(beside(conv)).toEqual(['a1', 'q2', 'a3'])
  })

  test('has to be a question on the shown branch', () => {
    const conv = open('a3')
    expect(branchQuestion(conv, get(conv, 'a2'), 'x')).toBeUndefined()
    expect(branchQuestion(conv, message('q9', null), 'x')).toBeUndefined()
    expect(shown(conv)).toEqual(['q1', 'a2', 'q2', 'a3'])
  })
})

test('a reply to be written again goes aside, and a question last stays', () => {
  const conv = open('a3')
  setReplyAside(conv)
  expect(shown(conv)).toEqual(['q1', 'a2', 'q2'])
  setReplyAside(conv)
  expect(shown(conv)).toEqual(['q1', 'a2', 'q2'])
  expect(beside(conv)).toEqual(['a1', 'a3'])
})

describe('a message the server put in the conversation', () => {
  test('goes at the end of the shown branch when it follows it, else beside it', () => {
    const conv = open('a3')
    place(conv, message('q3', 'a3'))
    place(conv, message('q4', 'a1'))
    expect(shown(conv)).toEqual(['q1', 'a2', 'q2', 'a3', 'q3'])
    expect(beside(conv)).toEqual(['a1', 'q4'])
  })

  test('is the first of an empty conversation', () => {
    const conv = open(null, [])
    place(conv, message('q1', null))
    expect(shown(conv)).toEqual(['q1'])
  })

  test('stays as the page has it when it is there already', () => {
    const conv = open('a3')
    place(conv, message('a3', 'q2', { content: 'the server’s' }))
    place(conv, message('a1', 'q1', { content: 'the server’s' }))
    expect(shown(conv)).toEqual(['q1', 'a2', 'q2', 'a3'])
    expect([get(conv, 'a3').content, get(conv, 'a1').content]).toEqual(['a3', 'a1'])
  })

  test('a queued edit takes the place of the question it edits, with all after it', () => {
    const conv = open('a3')
    place(conv, message('q5', 'a2'), true)
    expect(shown(conv)).toEqual(['q1', 'a2', 'q5'])
    expect(beside(conv)).toEqual(['a1', 'q2', 'a3'])
    // an edit of a question on another branch goes beside it
    place(conv, message('q6', 'a1'), true)
    expect(shown(conv)).toEqual(['q1', 'a2', 'q5'])
    // and one of the first question takes the whole branch's place
    place(conv, message('q7', null), true)
    expect(shown(conv)).toEqual(['q7'])
  })
})

test('siblings are the messages after the same one, oldest first, whichever branch they are on', () => {
  const conv = open('a1')
  const siblings = siblingsByParent(conv)
  expect(ids(siblings.get('q1') ?? [])).toEqual(['a1', 'a2'])
  expect(ids(siblings.get('') ?? [])).toEqual(['q1'])
  // saved in the same moment: by id, so that the order is the same each time
  const same = open('ab', [
    message('q1', null),
    message('ab', 'q1', { created: 9 }),
    message('aa', 'q1', { created: 9 }),
  ])
  expect(ids(siblingsByParent(same).get('q1') ?? [])).toEqual(['aa', 'ab'])
})
