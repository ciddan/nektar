// Pictures ComfyUI makes in the background, while the chat goes on (crates/nektar-server/src/
// turns/jobs.rs). The page follows each job the server has: the reply's image step as it changes,
// the newest preview, and at the end the note that says the pictures are done, with Nektar's
// look at them, which chat.svelte.ts follows as a reply.
import { untrack } from 'svelte'
import { SvelteMap } from 'svelte/reactivity'
import { noteArrived } from './chat.svelte'
import { store } from './convs.svelte'
import type { Conv, Msg } from './conv-types'
import { followStream } from './follow-stream'
import { chat } from './turn-state.svelte'
import { jobEventsPath, listJobs, type JobEvent, type JobInfo } from './turns-api'

export interface Job extends JobInfo {
  /** the newest preview of the picture, as a data URL */
  preview?: string
}

/** The jobs being followed, by id. */
export const jobs = new SvelteMap<string, Job>()

/** A conversation's jobs, oldest first. */
export const jobsIn = (conversation: string | undefined): Job[] =>
  [...jobs.values()].filter((j) => j.conversation === conversation)

/** The job making the pictures of a reply's step `at`. */
export const jobFor = (reply: string, at: number): Job | undefined =>
  [...jobs.values()].find((j) => j.reply === reply && j.at === at)

/**
 * Follows the pictures made in the background: those there are as the page opens, and after that
 * each a reply asks for, as it does, and any others as a turn ends. For a component that is always
 * there.
 */
export function watchJobs() {
  $effect(() => {
    if (chat.busy && !chat.background) return
    untrack(() => void loadJobs())
  })
}

/** Follows the jobs the server has that this page doesn't follow yet. */
async function loadJobs() {
  const listed = await listJobs().catch(() => [])
  for (const info of listed) {
    if (jobs.has(info.job)) continue
    const job = $state<Job>(info)
    jobs.set(info.job, job)
    void follow(job)
  }
}

/** Follows a job's events until its note is in, or the server no longer has it (it restarted):
 * the store has what became of it. */
async function follow(job: Job) {
  await followStream<JobEvent>(jobEventsPath(job.job), (event) => {
    apply(job, event)
    if (event.type !== 'end') return false
    jobs.delete(job.job)
    return true
  })
  jobs.delete(job.job)
}

function apply(job: Job, event: JobEvent) {
  switch (event.type) {
    case 'step':
      // (a job's step is a picture's)
      if (event.step.kind !== 'image') break
      job.step = event.step
      for (const reply of repliesShown(job.reply)) {
        if (reply.steps?.[job.at]) reply.steps[job.at] = event.step
        for (const file of event.files) {
          reply.files ??= []
          if (!reply.files.some((f) => f.hash === file.hash)) reply.files.push(file)
        }
      }
      break
    case 'preview':
      job.preview = event.src
      break
    case 'landed':
      job.landed = true
      job.look = event.look
      job.preview = undefined
      break
    case 'end':
      if (event.note) void noteArrived(job.conversation, event.note, event.reply, event.turn)
      break
    default:
      event satisfies never
  }
}

/** The reply `id` as the page has it: in the open conversation, and in the one being answered. */
function repliesShown(id: string): Msg[] {
  const convs = new Set([store.cur, store.answering].filter((c): c is Conv => !!c))
  return [...convs].flatMap((conv) =>
    [...conv.messages, ...conv.branches].filter((m) => m.id === id),
  )
}
