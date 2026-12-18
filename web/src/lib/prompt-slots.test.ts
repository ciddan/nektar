import { describe, expect, test } from 'vitest'
import { insertSlot, unknownSlots } from './prompt-slots'

describe('prompt slots', () => {
  test('names in braces that are not slots are found, each once', () => {
    const text = 'On {{current_date}} in {{ workspace }}: {{user}}, {{user}} and {{ }} {x}'
    expect(unknownSlots(text)).toEqual(['user'])
    expect(unknownSlots('No slots here.')).toEqual([])
  })

  test('a slot goes in place of the selection, the caret after it', () => {
    expect(insertSlot('Today is X.', 9, 10, 'current_date')).toEqual({
      text: 'Today is {{current_date}}.',
      caret: 25,
    })
    expect(insertSlot('', 0, 0, 'model')).toEqual({ text: '{{model}}', caret: 9 })
  })
})
