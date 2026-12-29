import { expect, test } from 'vitest'
import { owns, serveStateText } from './runners'

test('Nektar can start again what it started, also while that is starting', () => {
  const states = ['running', 'starting', 'external', 'failed', 'stopped'] as const
  expect(states.filter(owns)).toEqual(['running', 'starting'])
  expect(owns(undefined)).toBe(false)
})

test('a server whose state is not known is not running', () => {
  expect(serveStateText(undefined)).toBe('Not running')
})
