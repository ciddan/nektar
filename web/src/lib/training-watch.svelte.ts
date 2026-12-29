// The trainings and the pod they run on, as the page follows them: asked for every few seconds
// while a pod is rented, with the notes the server put in chats of them, which show where their
// chat is open. Nothing is asked for while nothing goes on, but when the page begins, comes to
// the front again, or a reply asks to train.
import { trainingNotes } from './trainings-api'
import { noteArrived } from './chat.svelte'
import { reloadConversations, store } from './convs.svelte'
import { loadRental, runpod } from './runpod.svelte'

/** how often the server is asked while a pod is rented, in ms */
const EVERY = 5000
/** and for this long after: the last notes come once the pod is over */
const LINGER = 60_000

let timer: ReturnType<typeof setTimeout> | undefined
/** the newest round: an older one that ends later starts no other */
let round = 0
let until = 0

/** Asks now, and goes on while there is something to follow. */
export async function watchTrainings() {
  clearTimeout(timer)
  const mine = ++round
  await Promise.all([loadRental(), takeNotes()])
  if (mine !== round) return
  if (runpod.rental?.open) until = Date.now() + LINGER
  if (Date.now() < until) timer = setTimeout(() => void watchTrainings(), EVERY)
}

/** what was seen of the notes: 0 before the first answer */
let seen = 0
let taking: Promise<void> | undefined

/** Shows the notes that came since the last time. One at a time, so that none is taken twice. */
const takeNotes = () => (taking ??= take().finally(() => (taking = undefined)))

async function take() {
  const came = await trainingNotes(seen).catch(() => null)
  if (!came) return
  seen = came.after
  // the server began anew since, or the computer slept for days
  if (came.missed && store.cur) await reloadConversations([store.cur.id]).catch(() => {})
  for (const { conversation, note, reply, turn } of came.notes) {
    void noteArrived(conversation, note, reply, turn)
  }
}
