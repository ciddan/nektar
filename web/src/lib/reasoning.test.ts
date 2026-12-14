import { describe, expect, test } from 'vitest'
import {
  chosenChoice,
  clampLevel,
  levelChoices,
  levelName,
  reasoningFrom,
  reasoningSaid,
} from './reasoning'
import type { ReasoningCaps } from './server-types'

const caps = (given: Partial<ReasoningCaps>): ReasoningCaps => ({
  kind: 'levels',
  levels: [],
  off: true,
  via: 'native',
  budgets: false,
  ...given,
})

// as the server works them out (reasoning.rs)
const qwen4 = caps({ levels: ['low', 'high', 'xhigh'], default: 'high', budgets: true })
const gptOss = caps({ levels: ['low', 'medium', 'high'], off: false, default: 'low' })
const onOff = caps({ default: 'none' })
const gemma = caps({ levels: ['low', 'medium', 'high'], via: 'budget', budgets: true })
const remote = caps({ kind: 'unknown', levels: ['low', 'medium', 'high'] })

describe('reasoning levels', () => {
  test('a level the model hasn’t goes to the nearest below, as the server clamps it', () => {
    expect(clampLevel('medium', qwen4)).toBe('low')
    expect(clampLevel('max', qwen4)).toBe('xhigh')
    expect(clampLevel('minimal', qwen4)).toBe('low')
    expect(clampLevel('none', qwen4)).toBe('none')
    expect(clampLevel('none', gptOss)).toBe('low')
    expect(clampLevel('xhigh', onOff)).toBe('xhigh')
    expect(clampLevel('high', caps({ kind: 'none' }))).toBe('default')
    // a remote model: as asked, but what it refused goes without a level
    expect(clampLevel('max', remote)).toBe('max')
    const refusedOff = {
      ...remote,
      off: false,
      levels: ['medium', 'high'] as ReasoningCaps['levels'],
    }
    expect(clampLevel('none', refusedOff)).toBe('default')
    expect(clampLevel('low', refusedOff)).toBe('default')
  })

  test('the picker offers the model’s own levels, with Off where it turns off', () => {
    const labels = (c: ReasoningCaps) => levelChoices(c).map((choice) => choice.label)
    expect(labels(qwen4)).toEqual(['Off', 'Default (High)', 'Low', 'High', 'Extra high'])
    expect(labels(gptOss)).toEqual(['Default (Low)', 'Low', 'Medium', 'High'])
    expect(labels(gemma)).toEqual(['Off', 'Default', 'Low', 'Medium', 'High'])
    expect(labels(onOff)).toEqual(['Off', 'On'])
    expect(labels(caps({ kind: 'none' }))).toEqual([])
    expect(labels(caps({ kind: 'always' }))).toEqual([])
    expect(levelChoices(undefined)).toEqual([])
  })

  test('a chat shows the level its model really uses', () => {
    expect(chosenChoice('medium', qwen4)).toBe('low')
    expect(chosenChoice('default', onOff)).toBe('none')
    expect(chosenChoice('xhigh', onOff)).toBe('high')
    expect(levelName('default', qwen4)).toBe('Default (High)')
    expect(levelName('medium', qwen4)).toBe('Low')
    expect(levelName('high', onOff)).toBe('On')
    expect(levelName('high', caps({ kind: 'always' }))).toBe('Always on')
    // a model not listed yet: the level as chosen
    expect(levelName('xhigh', undefined)).toBe('Extra high')
  })

  test('a reply says how much it reasoned, and why not as asked', () => {
    expect(reasoningSaid({ level: 'high' })).toBe('reasoning High')
    expect(reasoningSaid({ level: 'low', asked: 'medium' })).toBe(
      'reasoning Low · the model has no Medium',
    )
    expect(reasoningSaid({ level: 'default', asked: 'none' })).toBe(
      'reasoning at the model’s default · Off isn’t taken by this model: sent without a level',
    )
    expect(reasoningSaid({ level: 'high', budget: 4096 })).toBe(
      'reasoning High · thinking cut at 4,096 tokens',
    )
    expect(reasoningSaid({ level: 'high', skipped: true })).toBe(
      'reasoning High · no room left in the context to think',
    )
  })

  test('only a level’s name is one', () => {
    expect(reasoningFrom('xhigh')).toBe('xhigh')
    expect(reasoningFrom('ultra')).toBeUndefined()
    expect(reasoningFrom(true)).toBeUndefined()
  })
})
