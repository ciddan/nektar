import { expect, test } from 'vitest'
import { PHASES } from './turn-phases'

test('no phase of a turn passes for reading the prompt but those that are', () => {
  const reads = Object.entries(PHASES)
    .filter(([, words]) => words.said === 'Reading the prompt')
    .map(([phase]) => phase)
  // the first three aren't of a turn
  expect(reads).toEqual(['idle', 'error', 'stopped', 'reading'])
})

test('each phase has words of its own in the top bar, and a colour as long as the turn goes on', () => {
  const pills = Object.values(PHASES).map((words) => words.pill.text)
  expect(new Set(pills).size).toBe(pills.length)
  const quiet = Object.entries(PHASES).filter(([, words]) => words.pill.s === 'idle')
  expect(quiet.map(([phase]) => phase)).toEqual(['idle', 'error', 'stopped'])
})

test('the top bar says what the reply says, in fewer words where there are too many', () => {
  const shorter = Object.entries(PHASES).filter(([, words]) => words.pill.text !== words.said)
  expect(shorter.map(([, words]) => `${words.said}: ${words.pill.text}`)).toEqual([
    'Reading the prompt: Ready',
    'Reading the prompt: Error',
    'Reading the prompt: Stopped',
    'Waiting for ComfyUI to finish its images: Waiting for ComfyUI',
    'Writing the calls to its tools: Writing tool calls',
    'Summarizing the earlier messages: Summarizing',
  ])
})

test('the Monitor counts the work of the sandbox as running code, and what is written as writing', () => {
  const counted = (activity: string) =>
    Object.entries(PHASES)
      .filter(([, words]) => words.activity === activity)
      .map(([phase]) => phase)
  expect(counted('running')).toEqual(['running', 'cloning', 'installing', 'downloading'])
  expect(counted('writing')).toEqual(['writing', 'calling', 'summarizing'])
  expect(counted('loading')).toEqual(['waiting', 'loading'])
})
