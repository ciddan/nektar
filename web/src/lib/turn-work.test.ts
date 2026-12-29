import { describe, expect, test } from 'vitest'
import type { Msg } from './conv-types'
import type { Step } from './server-types'
import {
  phaseSaid,
  stepDetail,
  stepGoes,
  stepVerb,
  took,
  turnFlow,
  turnParts,
  workCounts,
} from './turn-work'

const run = (code: string, state: 'run' | 'ok' | 'err' = 'ok'): Step => ({
  kind: 'run',
  language: 'python',
  code,
  state,
})

const reply = (fields: Partial<Msg>): Msg => ({
  id: 'r1',
  parent: 'q1',
  created: 0,
  role: 'assistant',
  content: '',
  ...fields,
})

/** The parts as the tests read them: each round's thought, text and steps' places. */
function shape(msg: Msg, writing = false) {
  const { work, answer } = turnParts(msg, writing)
  return {
    work: work.map((r) => ({ thought: r.thought, said: r.said, steps: r.steps.map((s) => s.at) })),
    answer,
  }
}

// a turn of two rounds of tool calls and an answer, as the server writes it: the reasoning of a
// later round after a blank line, the text after the tools' results too
const reasoning = 'Read the metadata.\n\nCompare the graphs.\n\nThe masks missed.'
const content = 'Let me dig into the metadata.\n\nNow the graphs:\n\nFound it: the masks.'
const steps = [run('meta()', 'err'), run('meta2()'), run('diff()')]
const rounds = [
  {
    reasoning: 'Read the metadata.'.length,
    content: 'Let me dig into the metadata.'.length,
    steps: 2,
  },
  {
    reasoning: 'Read the metadata.\n\nCompare the graphs.'.length,
    content: 'Let me dig into the metadata.\n\nNow the graphs:'.length,
    steps: 3,
  },
]

describe('a reply cut into its work and its answer', () => {
  test('each round in order: its thought, what it said, its steps; then the answer', () => {
    expect(shape(reply({ reasoning, content, steps, rounds }))).toEqual({
      work: [
        { thought: 'Read the metadata.', said: 'Let me dig into the metadata.', steps: [0, 1] },
        { thought: 'Compare the graphs.', said: 'Now the graphs:', steps: [2] },
        { thought: 'The masks missed.', said: '', steps: [] },
      ],
      answer: 'Found it: the masks.',
    })
  })

  test('while written, a round with steps after the last end is still a round: no answer yet', () => {
    const writing = reply({
      reasoning: 'Read the metadata.\n\nCompare the graphs.',
      content: 'Let me dig into the metadata.\n\nNow the graphs:',
      steps: [...steps.slice(0, 2), run('diff()', 'run')],
      rounds: rounds.slice(0, 1),
    })
    expect(shape(writing, true)).toEqual({
      work: [
        { thought: 'Read the metadata.', said: 'Let me dig into the metadata.', steps: [0, 1] },
        { thought: 'Compare the graphs.', said: 'Now the graphs:', steps: [2] },
      ],
      answer: '',
    })
  })

  test('while written, text after the last round with no steps of its own is the answer', () => {
    const answering = reply({ reasoning, content, steps, rounds })
    expect(shape(answering, true).answer).toBe('Found it: the masks.')
  })

  test('a reply from before round ends were kept: its work is one round, its text all answer', () => {
    expect(shape(reply({ reasoning, content, steps }))).toEqual({
      work: [{ thought: reasoning, said: '', steps: [0, 1, 2] }],
      answer: content,
    })
  })

  test('ends that no longer fit the text, as after an edit, are let go of', () => {
    const edited = reply({ reasoning, content: 'Short now.', steps, rounds })
    expect(shape(edited)).toEqual({
      work: [{ thought: reasoning, said: '', steps: [0, 1, 2] }],
      answer: 'Short now.',
    })
    const backwards = reply({ reasoning, content, steps, rounds: rounds.toReversed() })
    expect(shape(backwards).answer).toBe(content)
  })

  test('stopped among its tools, the last thing the model said is the answer', () => {
    const stopped = reply({
      reasoning: 'Read the metadata.',
      content: 'Let me dig into the metadata.',
      steps: [run('meta()', 'err')],
    })
    expect(shape(stopped)).toEqual({
      work: [{ thought: 'Read the metadata.', said: '', steps: [0] }],
      answer: 'Let me dig into the metadata.',
    })
  })

  test('a reply with no work has no rounds, only its answer', () => {
    expect(shape(reply({ content: 'Hello there!' }))).toEqual({ work: [], answer: 'Hello there!' })
  })
})

/** The flow as the tests read it: each stretch's rounds (thought, steps' places), or the text. */
function flow(msg: Msg, writing = false) {
  return turnFlow(turnParts(msg, writing)).map((part) =>
    part.kind === 'text'
      ? part.text
      : part.rounds.map((r) => ({ thought: r.thought, steps: r.steps.map((s) => s.at) })),
  )
}

describe('a reply laid out as it was written, its work between its text', () => {
  test('the steps and the next thought between two texts make one stretch', () => {
    expect(flow(reply({ reasoning, content, steps, rounds }))).toEqual([
      [{ thought: 'Read the metadata.', steps: [] }],
      'Let me dig into the metadata.',
      [
        { thought: '', steps: [0, 1] },
        { thought: 'Compare the graphs.', steps: [] },
      ],
      'Now the graphs:',
      [
        { thought: '', steps: [2] },
        { thought: 'The masks missed.', steps: [] },
      ],
      'Found it: the masks.',
    ])
  })

  test('a text stays where it was as the reply is written: what comes after goes under it', () => {
    const base = { reasoning: 'Read the metadata.', rounds: [] }
    const saying = reply({ ...base, content: 'Let me dig into the metadata.' })
    const stepping = reply({ ...base, content: saying.content, steps: [run('meta()', 'run')] })
    expect(flow(saying, true)).toEqual([
      [{ thought: 'Read the metadata.', steps: [] }],
      'Let me dig into the metadata.',
    ])
    expect(flow(stepping, true)).toEqual([
      [{ thought: 'Read the metadata.', steps: [] }],
      'Let me dig into the metadata.',
      [{ thought: '', steps: [0] }],
    ])
  })

  test('a round that said nothing: its thought and its steps are one', () => {
    const quiet = reply({
      reasoning: 'Read the metadata.\n\nThe masks missed.',
      content: 'Found it.',
      steps: [run('meta()')],
      rounds: [{ reasoning: 'Read the metadata.'.length, content: 0, steps: 1 }],
    })
    expect(flow(quiet)).toEqual([
      [
        { thought: 'Read the metadata.', steps: [0] },
        { thought: 'The masks missed.', steps: [] },
      ],
      'Found it.',
    ])
  })

  test('a reply from before round ends were kept: all its work, then all its text', () => {
    expect(flow(reply({ reasoning, content, steps }))).toEqual([
      [{ thought: reasoning, steps: [0, 1, 2] }],
      content,
    ])
  })
})

describe('what the panel says', () => {
  test("a step's state, as the panel marks it", () => {
    expect(stepGoes(run('x', 'run'))).toBe('going')
    expect(stepGoes({ ...run('x'), state: 'queued' })).toBe('going')
    expect(stepGoes(run('x', 'err'))).toBe('err')
    expect(stepGoes(run('x'))).toBe('ok')
  })

  test('a step says what it does, did, could not do or was stopped at', () => {
    const verbs = { going: 'Clones', ok: 'Cloned', err: "Couldn't clone", stopped: 'Stopped' }
    const said = (['run', 'queued', 'running', 'ok', 'err', 'stopped'] as const).map((state) =>
      stepVerb({ state }, verbs),
    )
    expect(said).toEqual(['Clones', 'Clones', 'Clones', 'Cloned', "Couldn't clone", 'Stopped'])
  })

  test('a step saved with no state, or one the page does not know, says what it did', () => {
    const verbs = { going: 'Clones', ok: 'Cloned', err: "Couldn't clone", stopped: 'Stopped' }
    for (const state of [undefined, 'unknown', 'toString'])
      expect(stepVerb({ state: state as never }, verbs)).toBe('Cloned')
  })

  test('what the work comes to: only rounds that took steps count, and only steps that failed', () => {
    const stopped = { ...run('c'), state: 'stopped' } as Step
    const steps = [run('a'), run('b', 'err'), stopped, run('d', 'run')]
    const placed = steps.map((step, at) => ({ step, at }))
    const work = [
      { thought: 'four', said: '', steps: placed.slice(0, 1) },
      { thought: 'two', said: 'So.', steps: placed.slice(1) },
      { thought: 'last', said: '', steps: [] },
    ]
    expect(workCounts(work)).toEqual({ rounds: 2, steps: 4, failed: 1, thought: 11 })
    expect(workCounts([])).toEqual({ rounds: 0, steps: 0, failed: 0, thought: 0 })
  })

  test('the time it took, in seconds, minutes or hours', () => {
    expect(took(8.4)).toBe('8 s')
    expect(took(372)).toBe('6 min 12 s')
    expect(took(3840)).toBe('1 h 4 min')
  })

  test('what a step in progress does: the first line of its code', () => {
    expect(stepDetail(run('\n  import os\nprint(1)'))).toBe('import os')
    const later = { kind: 'dream', state: 'ok' } as unknown as Step
    expect(stepDetail(later)).toBe('')
    expect(phaseSaid('running')).toBe('Running code')
    expect(phaseSaid('retrying')).toBe('Trying again')
    expect(phaseSaid('calling')).toBe('Writing the calls to its tools')
  })
})
