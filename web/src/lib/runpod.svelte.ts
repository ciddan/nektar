// RunPod, which rents GPUs to train LoRAs on, as Settings sets it up: the key, the pod template
// and the GPUs. The settings are Nektar's own; what the account has to say of them is asked of
// RunPod, which may take a while, so the two load apart. The rental is what Nektar itself knows of
// the pod it rents.
import * as runpodApi from './runpod-api'
import * as trainingsApi from './trainings-api'
import type {
  RunPodAccount,
  RunPodRental,
  RunPodSettings,
  RunPodStatus,
  Training,
  TrainingPace,
} from './server-types'
import { dollars } from './runpod-rental'
import { errorMessage, latest } from './util'

export const runpod = $state({
  /** null until the server answers, or when it doesn't */
  status: null as RunPodStatus | null,
  /** what RunPod says; null until it answers, and without a key */
  account: null as RunPodAccount | null,
  /** RunPod is being asked */
  checking: false,
  /** a save is under way */
  busy: false,
  /** why the last save failed */
  error: '',
  /** the GPU rented now, or the last one; null when none ever was, or before it is known */
  rental: null as RunPodRental | null,
  /** the latest trainings, the newest first */
  trainings: [] as Training[],
  /** how long trainings have taken, by GPU */
  paces: [] as TrainingPace[],
  /** the server is being told what becomes of the pod */
  ending: false,
})

/** the questions to RunPod: an answer to an older one is of settings since changed */
const questions = latest()

export async function loadRunPod() {
  void loadRental()
  try {
    runpod.status = await runpodApi.runpodStatus()
  } catch {
    runpod.status = null
  }
  await checkAccount()
}

async function checkAccount() {
  const newest = questions.next()
  if (!runpod.status?.has_key) {
    runpod.account = null
    runpod.checking = false
    return
  }
  runpod.checking = true
  let account: RunPodAccount
  try {
    account = await runpodApi.runpodAccount()
  } catch (e) {
    const why = errorMessage(e)
    account = { balance: null, template: null, gpus: null, problems: [why], strays: [] }
  }
  if (!newest()) return
  runpod.account = account
  runpod.checking = false
}

/** Asks again for the rental, the trainings, and how long they take. What can't be had stays as it was last seen. */
export async function loadRental() {
  const wasOpen = runpod.rental?.open
  try {
    ;[runpod.rental, runpod.trainings, runpod.paces] = await Promise.all([
      runpodApi.runpodRental(),
      trainingsApi.trainings(),
      trainingsApi.trainingPaces(),
    ])
  } catch {
    return
  }
  // what it cost has gone from the balance
  if (wasOpen && !runpod.rental?.open) await checkAccount()
}

/** Ends the rental, and its pod, once what was trained on it is fetched, or without it. */
export const endRental = (id: string, withoutFiles = false) =>
  tell(() => runpodApi.endRunPodRental(id, withoutFiles))

/** Has a stopped pod started again for what is on it, for at most `cap` dollars in all. */
export const fetchAgain = (id: string, cap?: number) =>
  tell(() => runpodApi.fetchFromRunPod(id, cap))

async function tell(how: () => Promise<RunPodRental | null>) {
  runpod.ending = true
  try {
    runpod.rental = await how()
    runpod.error = ''
  } catch (e) {
    runpod.error = errorMessage(e)
  } finally {
    runpod.ending = false
  }
}

/** Lets the pod there is cost more. Throws when it can't. */
export async function raiseCap(id: string, cap: number) {
  runpod.rental = await runpodApi.raiseRunPodCap(id, cap)
}

/** What a card that asks for a pod needs to know, unless it is known already. */
export async function loadForApproval() {
  if (!runpod.status) await loadRunPod()
  runpod.paces = await trainingsApi.trainingPaces().catch(() => runpod.paces)
}

/** Stops a training, or takes it from the queue. */
export async function stopTraining(id: string) {
  try {
    runpod.trainings = await trainingsApi.stopTraining(id)
    runpod.error = ''
  } catch (e) {
    runpod.error = errorMessage(e)
  }
}

/** How RunPod is set up, in words. */
export function runpodText(): string {
  const { status, account, checking } = runpod
  if (!status?.has_key) return 'Not set up'
  if (checking || !account) return 'Checking…'
  if (account.problems.length) return 'Needs a look'
  if (!status.settings.template) return 'No template chosen'
  return account.balance === null ? 'Ready' : `Ready · ${dollars(account.balance)} left`
}

/** Everything a pod needs is there. */
export const runpodReady = (): boolean =>
  !!runpod.status?.has_key &&
  !!runpod.status.settings.template &&
  !!runpod.account &&
  !runpod.account.problems.length

/** Saves a change to the settings, and says on the card why when it is refused. `key`: a new key;
 * null takes the saved one away; left out, the saved one stays. */
export async function saveRunPod(change: Partial<RunPodSettings>, key?: string | null) {
  runpod.error = await save(change, key)
  await checkAccount()
}

/** Saves the limits; answers why they were refused, which is said beside them and not on the
 * card, or nothing. */
export async function saveRunPodLimits(limits: RunPodSettings['limits']): Promise<string> {
  const refused = await save({ limits })
  if (!refused) runpod.error = ''
  await checkAccount()
  return refused
}

/** Saves a change; answers why it was refused, or nothing. */
async function save(change: Partial<RunPodSettings>, key?: string | null): Promise<string> {
  const status = runpod.status
  if (!status) return ''
  runpod.busy = true
  try {
    const settings = { ...status.settings, ...change }
    runpod.status = await runpodApi.saveRunPodSettings(
      key === undefined ? settings : { ...settings, key },
    )
    return ''
  } catch (e) {
    return errorMessage(e)
  } finally {
    runpod.busy = false
  }
}
