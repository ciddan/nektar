// What a training made, as the page lays it out: its checkpoints in the order they were made, each
// with the sample pictures of its step, to choose from.
import type { TrainingFile } from './server-types'

export interface Checkpoint {
  /** tells it from the training's others */
  key: string
  run: number
  /** 0: from before the training */
  step: number
  /** the LoRA; none where only pictures were made, or it didn't stay on the pod */
  lora?: TrainingFile
  samples: TrainingFile[]
}

const keyOf = ({ run, step }: TrainingFile) => `${run}:${step}`

/** The checkpoints, the pictures from before the training first. */
export function checkpoints(files: TrainingFile[]): Checkpoint[] {
  const all = new Map<string, Checkpoint>()
  for (const file of files) {
    if (file.kind === 'optimizer') continue
    const key = keyOf(file)
    const one = all.get(key) ?? { key, run: file.run, step: file.step, samples: [] }
    if (file.kind === 'lora') one.lora = file
    else one.samples.push(file)
    all.set(key, one)
  }
  const inOrder = [...all.values()].toSorted((a, b) => a.run - b.run || a.step - b.step)
  for (const one of inOrder) one.samples.sort((a, b) => promptOf(a.name) - promptOf(b.name))
  return inOrder
}

/** Which of the training's prompts a sample is of: `<time>__<step>_<prompt>.jpg`. */
export const promptOf = (name: string): number => Number(/_(\d+)\.\w+$/.exec(name)?.[1] ?? 0)

/** What goes when only the checkpoints `kept` stay: the others with their pictures, and with the
 * last LoRA also what is of use only beside one. */
export function toDelete(files: TrainingFile[], kept: Set<string>): TrainingFile[] {
  const loraStays = files.some((file) => file.kind === 'lora' && kept.has(keyOf(file)))
  return files.filter((file) =>
    file.kind === 'optimizer' || file.step === 0 ? !loraStays : !kept.has(keyOf(file)),
  )
}

/** The pictures a checkpoint's preview is chosen from: its own first, then the training's others. */
export const previewsFor = (one: Checkpoint, all: Checkpoint[]): TrainingFile[] => [
  ...one.samples,
  ...all.filter((other) => other.key !== one.key).flatMap((other) => other.samples),
]

/** The name a checkpoint gets in ComfyUI to begin with: the training's, with its step when it is
 * one of several. */
export const comfyName = (training: string, one: Checkpoint, of: number): string =>
  of > 1 ? `${training}-${one.step}` : training

export const totalSize = (files: TrainingFile[]): number =>
  files.reduce((sum, file) => sum + file.size, 0)
