import { expect, test } from 'vitest'
import type { TrainingFile } from './server-types'
import {
  checkpoints,
  comfyName,
  previewsFor,
  promptOf,
  toDelete,
  totalSize,
} from './training-files'

const lora = (step: number, run = 1): TrainingFile => ({
  run,
  name: `mira_${step}.safetensors`,
  kind: 'lora',
  step,
  size: 200,
  comfy: null,
})
const sample = (step: number, prompt: number): TrainingFile => ({
  run: 1,
  name: `17__${String(step).padStart(9, '0')}_${prompt}.jpg`,
  kind: 'sample',
  step,
  size: 10,
  comfy: null,
})
const optimizer: TrainingFile = {
  run: 1,
  name: 'optimizer.pt',
  kind: 'optimizer',
  step: 1000,
  size: 100,
  comfy: null,
}
const files = [
  lora(1000),
  sample(1000, 10),
  sample(1000, 2),
  lora(250),
  sample(250, 2),
  sample(0, 2),
  optimizer,
  lora(250, 2),
]

test('each checkpoint has the pictures of its step, in the order of their prompts', () => {
  const all = checkpoints(files)
  expect(all.map((c) => [c.run, c.step, !!c.lora, c.samples.length])).toEqual([
    [1, 0, false, 1],
    [1, 250, true, 1],
    [1, 1000, true, 2],
    [2, 250, true, 0],
  ])
  expect(all[2]?.samples.map((s) => promptOf(s.name))).toEqual([2, 10])
})

test('what is not kept goes with its pictures, and the rest with the last LoRA', () => {
  const others = toDelete(files, new Set(['1:1000']))
  expect(others).toEqual([lora(250), sample(250, 2), lora(250, 2)])
  expect(totalSize(others)).toBe(410)
  expect(toDelete(files, new Set())).toEqual(files)
})

test("a checkpoint's preview is one of its own pictures first, and its name says which it is", () => {
  const all = checkpoints(files)
  const last = all.find((c) => c.step === 1000)
  if (!last) throw new Error('No checkpoint of step 1000')
  const previews = previewsFor(last, all).map((s) => [s.step, promptOf(s.name)])
  expect(previews).toEqual([
    [1000, 2],
    [1000, 10],
    [0, 2],
    [250, 2],
  ])
  expect(comfyName('mira', last, 1)).toBe('mira')
  expect(comfyName('mira', last, 2)).toBe('mira-1000')
})
