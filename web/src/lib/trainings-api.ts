// The LoRA trainings, what they made, and putting it into ComfyUI.
import type { Msg } from './conv-types'
import { getJson, postJson } from './http'
import type {
  ComfySaved,
  LoraPlaces,
  Training,
  TrainingFile,
  TrainingFiles,
  TrainingPace,
} from './server-types'

/** The latest trainings, the newest first; with `ask`, those one call in a chat asked for. */
export const trainings = (ask?: string) =>
  getJson<Training[]>(ask ? `/trainings?ask=${encodeURIComponent(ask)}` : '/trainings')

/** How long trainings have taken, on each GPU that has trained any. */
export const trainingPaces = () => getJson<TrainingPace[]>('/trainings/paces')

/** The GPUs a pod may be rented with, at their prices now at most, and what it may cost. */
export interface PodApproval {
  gpus: { id: string; price: number }[]
  cap_usd: number
}

/** Approves the trainings a chat asked for: with a pod rented for them, or for the pod there is,
 * with a higher cap if one is given. */
export const approveTrainings = (ask: string, how: { rent: PodApproval } | { cap_usd?: number }) =>
  postJson<Training[]>(`/trainings/asks/${encodeURIComponent(ask)}/approve`, how)

export const rejectTrainings = (ask: string) =>
  postJson<Training[]>(`/trainings/asks/${encodeURIComponent(ask)}/reject`, {})

export interface ArrivedNote {
  conversation: string
  note: Msg
  /** the model's answer to it, which turn `turn` writes */
  reply?: Msg
  turn?: string
}

/** The notes of trainings put in chats since `after`; none with 0, which asks where to begin.
 * `missed`: others came that the server no longer lists. */
export const trainingNotes = (after: number) =>
  getJson<{ notes: ArrivedNote[]; after: number; missed: boolean }>(
    `/trainings/notes?after=${after}`,
  )

/** Stops a training, or takes it from the queue. */
export const stopTraining = (id: string) =>
  postJson<Training[]>(`/trainings/${encodeURIComponent(id)}/stop`, {})

/** What a training made that is here. */
export const trainingFiles = (id: string) =>
  getJson<TrainingFiles>(`/trainings/${encodeURIComponent(id)}/files`)

/** Where one of its files is; with `?save=true`, to save it. */
export const trainingFilePath = (id: string, run: number, name: string) =>
  `/trainings/${encodeURIComponent(id)}/files/${run}/${encodeURIComponent(name)}`

export const deleteTrainingFiles = (id: string, files: TrainingFile[]) =>
  postJson<Training[]>(`/trainings/${encodeURIComponent(id)}/files/delete`, {
    files: files.map(({ run, name }) => ({ run, name })),
  })

/** Where in ComfyUI a trained LoRA can be put. */
export const loraPlaces = () => getJson<LoraPlaces>('/trainings/comfyui')

interface PickedFile {
  run: number
  name: string
}

/** Puts a checkpoint into ComfyUI, as `as`, with one of the training's samples as its preview. */
export const saveToComfy = (
  id: string,
  how: PickedFile & { as: string; root: string; folder: string; preview: PickedFile | null },
) => postJson<ComfySaved>(`/trainings/${encodeURIComponent(id)}/comfyui`, how)

/** Gives a checkpoint that is in ComfyUI another preview. */
export const changeComfyPreview = (id: string, how: PickedFile & { preview: PickedFile }) =>
  postJson<void>(`/trainings/${encodeURIComponent(id)}/comfyui/preview`, how)
