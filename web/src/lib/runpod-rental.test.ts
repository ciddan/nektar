import { expect, test } from 'vitest'
import {
  aheadOf,
  capToFetch,
  costText,
  estimate,
  longest,
  rentalText,
  roomyCap,
  samplesText,
  shownTrainings,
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
  fetching: null,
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
  stuck: false,
  pods,
  pods_tried: 3,
})

test('a rental says what it is doing', () => {
  expect(rentalText(rental([]))).toBe('Looking for a free GPU')
  expect(rentalText(rental([pod({ state: 'creating' })]))).toBe('Asking RunPod for a pod')
  expect(rentalText(rental([pod({})]))).toBe('Starting')
  expect(rentalText(rental([pod({ state: 'ready' })]))).toBe('Ready to train')
  expect(rentalText(rental([pod({ state: 'ready' })]), true)).toBe('Training')
  expect(rentalText(rental([pod({ state: 'ending' })]))).toBe('Ending')
  expect(rentalText(rental([pod({ state: 'gone' })], false))).toBe('Ended')
  const fetching = { training: 'mira', done_bytes: 0, total_bytes: 9 }
  expect(rentalText(rental([pod({ state: 'ending', fetching })]))).toBe(
    'Ending, once what it trained is fetched',
  )
  const stuck = { ...rental([pod({ state: 'ending' })]), stuck: true }
  expect(rentalText(stuck)).toBe('Stopped, with files on it')
  // starting it again is paid for by what is left of the cap, or by a dollar or three more
  expect(capToFetch(stuck)).toBeUndefined()
  expect(capToFetch({ ...stuck, spent: 49.5 })).toBe(53)
})

test('a training says what became of what it made', () => {
  const done = { state: 'done' as const, ended: 1 }
  expect(trainingText(training(done))).toBe('Done · 1,000 steps')
  expect(trainingText(training({ ...done, coming: true }))).toContain('· being fetched')
  expect(trainingText(training({ ...done, lost: true }))).toContain('· lost with its pod')
  const some = training({ ...done, lost: true, loras: 2 })
  expect(trainingText(some)).toContain('· some of it was lost with its pod')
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
  loras: 0,
  samples: 0,
  bytes: 0,
  coming: false,
  lost: false,
  stopping: false,
  created: 0,
  started: null,
  ended: null,
  why: null,
  ask: null,
  ...change,
})

test('samples say which steps they are of', () => {
  expect(samplesText([250])).toBe('step 250')
  expect(samplesText([0])).toBe('before the training')
  expect(samplesText([0, 250, 500, 1000])).toBe('before the training, steps 250, 500 and 1,000')
})

test('a training that waits says how many go before it on the pod there is', () => {
  const of = (id: string, state: Training['state']) => training({ id, state })
  const last = of('last', 'waiting')
  const second = of('second', 'waiting')
  const next = of('next', 'queued')
  const all = [
    last,
    of('unasked', 'asked'),
    second,
    next,
    of('runs', 'training'),
    of('over', 'done'),
  ]
  const ready = rental([pod({ state: 'ready' })])
  expect(aheadOf(last, all, ready)).toBe(3)
  expect(aheadOf(second, all, ready)).toBe(2)
  expect(aheadOf(last, all, null)).toBeUndefined()
  expect(aheadOf(last, all, rental([]))).toBeUndefined()
  expect(aheadOf(last, all, rental([pod({ state: 'ending' })]))).toBeUndefined()
  expect(trainingText(last, 3)).toBe('In line for the pod, after 3 others · 1,000 steps')
  expect(trainingText(last, 1)).toBe('In line for the pod, after 1 other · 1,000 steps')
  expect(trainingText(next, 1)).toBe('Next on the pod · 1,000 steps')
  expect(trainingText(next, 2)).toBe('In line on the pod, after 2 others · 1,000 steps')
  expect(trainingText(last, 0)).toBe('In line for the pod · 1,000 steps')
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
  const kept = newestFirst.map((t) => (t.id === 'a' ? { ...t, bytes: 5 } : t))
  expect(shownTrainings(kept, 1, true).map((t) => t.id)).toEqual(['d', 'e', 'c', 'a'])
})

test('a time is told roughly', () => {
  expect(timeText(20_000)).toBe('a minute')
  expect(timeText(40 * 60_000)).toBe('40 minutes')
  expect(timeText(3.5 * 3_600_000)).toBe('3.5 hours')
  expect(longest(50, 2.5)).toBe('20.0 hours')
})

test('what a pod is likely to cost is told by what trainings took there before', () => {
  const minute = 60_000
  const pace = { gpu: 'gpu', start_ms: 13 * minute, load_ms: 2 * minute, step_ms: 6000 }
  const none = { ...pace, step_ms: null }
  const two = [training({}), training({})]
  expect(estimate(two, 3, undefined, true)).toBeUndefined()
  expect(estimate(two, 3, none, true)).toBeUndefined()
  // on a new pod: 13 minutes to begin, 2 to load the second, 200 to train, 5 to end
  expect(estimate(two, 3, pace, true)).toEqual({ ms: 220 * minute, cost: 11 })
  // how long one loads isn't known of those from before it was kept
  expect(estimate(two, 3, { ...pace, load_ms: null }, true)?.ms).toBe(218 * minute)
  // on one that trains: one goes on, one is to load, and one is over
  const there = [
    training({ step: 470, state: 'training' }),
    training({}),
    training({ state: 'done', step: 1000 }),
  ]
  expect(estimate(there, 3, pace, false)).toEqual({ ms: 160 * minute, cost: 8 })
  expect(estimate([], 3, pace, true)).toEqual({ ms: 5 * minute, cost: 0.25 })
  expect(roomyCap(9)).toBe(15)
  expect(roomyCap(900)).toBe(1000)
})
