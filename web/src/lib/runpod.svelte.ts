// RunPod, which rents GPUs to train LoRAs on, as Settings sets it up: the key, the pod template
// and the GPUs. The settings are Nektar's own; what the account has to say of them is asked of
// RunPod, which may take a while, so the two load apart.
import * as api from './api'

export const runpod = $state({
  /** null until the server answers, or when it doesn't */
  status: null as api.RunPodStatus | null,
  /** what RunPod says; null until it answers, and without a key */
  account: null as api.RunPodAccount | null,
  /** RunPod is being asked */
  checking: false,
  /** a save is under way */
  busy: false,
  /** why the last save failed */
  error: '',
})

/** the newest question to RunPod: an answer to an older one is of settings since changed */
let asked = 0

export async function loadRunPod() {
  try {
    runpod.status = await api.runpodStatus()
  } catch {
    runpod.status = null
  }
  await checkAccount()
}

async function checkAccount() {
  const mine = ++asked
  if (!runpod.status?.has_key) {
    runpod.account = null
    runpod.checking = false
    return
  }
  runpod.checking = true
  let account: api.RunPodAccount
  try {
    account = await api.runpodAccount()
  } catch (e) {
    const why = e instanceof Error ? e.message : String(e)
    account = { balance: null, template: null, gpus: null, problems: [why] }
  }
  if (mine !== asked) return
  runpod.account = account
  runpod.checking = false
}

/** Dollars, with their cents. */
export const dollars = (n: number): string =>
  n.toLocaleString('en-US', { style: 'currency', currency: 'USD' })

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

/** Saves a change to the settings. `key`: a new key; null takes the saved one away; left out,
 * the saved one stays. */
export async function saveRunPod(change: Partial<api.RunPodSettings>, key?: string | null) {
  const status = runpod.status
  if (!status) return
  runpod.busy = true
  try {
    const settings = { ...status.settings, ...change }
    runpod.status = await api.saveRunPodSettings(
      key === undefined ? settings : { ...settings, key },
    )
    runpod.error = ''
  } catch (e) {
    runpod.error = e instanceof Error ? e.message : String(e)
  } finally {
    runpod.busy = false
  }
  await checkAccount()
}
