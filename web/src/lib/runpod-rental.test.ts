import { expect, test } from 'vitest'
import {
  costText,
  estimate,
  longest,
  rentalText,
  roomyCap,
  shownTrainings,
  stepsLeft,
  timeText,
  trainingText,
} from './runpod-rental'
import type { RunPodPod, RunPodRental, Training } from './server-types'

const pod = (change: Partial<RunPodPod>): RunPodPod => ({
  name: 'nektar-a',
  state: 'starting',
  gpu: 'gpu',
  price: 2.69,
  data_center: null,
  created: 0,
  ended: null,
  why: null,
  download: null,
  toolkit: null,
  ...change,
})

const rental = (pods: RunPodPod[], open = true): RunPodRental => ({
  id: 'r',
  open,
  cap_usd: 50,
  spent: 0,
  why: null,
  trouble: null,
  pods,
})

test('a rental says what it is doing', () => {
  expect(rentalText(rental([]))).toBe('Looking for a free GPU')
  expect(rentalText(rental([pod({ state: 'creating' })]))).toBe('Asking RunPod for a pod')
  expect(rentalText(rental([pod({})]))).toBe('Starting')
  expect(rentalText(rental([pod({ state: 'ready' })]))).toBe('Ready to train')
  expect(rentalText(rental([pod({ state: 'ready' })]), true)).toBe('Training')
  expect(rentalText(rental([pod({ state: 'ending' })]))).toBe('Ending')
  expect(rentalText(rental([pod({ state: 'gone' })], false))).toBe('Ended')
})

test('a second pod is told as one, and a download with its speed once known', () => {
  const download = { done_bytes: 12e9, total_bytes: 26.3e9, bytes_per_second: null }
  const slow = pod({ state: 'gone' })
  expect(rentalText(rental([slow, pod({ download })]))).toBe(
    'Downloading the base model, pod 2 of 3: 12 of 26 GB',
  )
  expect(rentalText(rental([pod({ download: { ...download, bytes_per_second: 1.24e9 } })]))).toBe(
    'Downloading the base model: 12 of 26 GB, 1,240 MB/s',
  )
})

test('what it costs is told with the pod that does, while there is one', () => {
  expect(costText(rental([]))).toBe('$0.00 of at most $50.00')
  expect(costText(rental([pod({ data_center: 'EU-RO-1' })]))).toBe(
    '$0.00 of at most $50.00 · $2.69 an hour · EU-RO-1 · nektar-a',
  )
})

const training = (change: Partial<Training>): Training => ({
  id: 't',
  name: 'mira',
  state: 'waiting',
  step: 0,
  steps: 1000,
  pictures: 20,
  excluded: 0,
  info: '',
  stopping: false,
  created: 0,
  started: null,
  ended: null,
  why: null,
  ask: null,
  ...change,
})

test('a training says how far it is', () => {
  expect(trainingText(training({}))).toBe('Waiting for a pod · 1,000 steps')
  const runs = { state: 'training', info: 'Loading model' } as const
  expect(trainingText(training(runs))).toBe('Loading model')
  expect(trainingText(training({ ...runs, step: 430 }))).toBe('Step 430 of 1,000')
  expect(trainingText(training({ ...runs, stopping: true }))).toBe('Stopping')
  expect(trainingText(training({ state: 'failed', why: 'The GPU ran out of memory.' }))).toBe(
    'Failed: The GPU ran out of memory.',
  )
})

test('trainings are shown in their turn, then the last few that are over', () => {
  const newestFirst = [
    training({ id: 'e' }),
    training({ id: 'd', state: 'training' }),
    training({ id: 'c', state: 'done' }),
    training({ id: 'b', state: 'failed' }),
    training({ id: 'a', state: 'done' }),
  ]
  expect(shownTrainings(newestFirst, 2).map((t) => t.id)).toEqual(['d', 'e', 'c', 'b'])
})

test('a time is told roughly', () => {
  expect(timeText(20_000)).toBe('a minute')
  expect(timeText(40 * 60_000)).toBe('40 minutes')
  expect(timeText(3.5 * 3_600_000)).toBe('3.5 hours')
  expect(longest(50, 2.5)).toBe('20.0 hours')
})

test('what a pod is likely to cost is told by what trainings took there before', () => {
  const left = stepsLeft([
    training({ step: 400, state: 'training' }),
    training({}),
    training({ state: 'done', step: 1000 }),
  ])
  expect(left).toBe(1600)
  expect(estimate(left, 3, undefined)).toBeUndefined()
  const pace = { gpu: 'gpu', start_ms: 15 * 60_000, step_ms: 6000 }
  // 15 minutes to begin, 160 to train, 5 to end
  expect(estimate(left, 3, pace)).toEqual({ ms: 3 * 3_600_000, cost: 9 })
  expect(roomyCap(9)).toBe(15)
  expect(roomyCap(900)).toBe(1000)
})
