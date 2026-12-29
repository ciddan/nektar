// Other apps, such as Loom: each has a name and a key, which it sends to use Nektar's API from
// another machine and the routes under /apps, and the skills offered to it, the only ones it sees
// and runs there. Settings makes them; the skill library offers skills to them. The server keeps
// only a key's hash (store/apps.rs): a key is shown once, when it's made.
import * as store from './store-api'
import { errorMessage } from './util'

export const clientApps = $state({
  /** null until the server answers, or when it doesn't */
  list: null as store.ClientApp[] | null,
  /** a change is under way */
  busy: false,
  /** why the last change failed */
  error: '',
  /** the key just made, shown until it's dismissed: never again after */
  shown: null as { id: string; key: string } | null,
})

export async function loadApps() {
  try {
    clientApps.list = await store.getApps()
  } catch {
    clientApps.list = null
  }
}

/** Runs a change, then lists the apps again: its error, if any, stays shown. */
async function change(work: () => Promise<void>): Promise<boolean> {
  clientApps.busy = true
  clientApps.error = ''
  try {
    await work()
    return true
  } catch (e) {
    clientApps.error = errorMessage(e)
    return false
  } finally {
    clientApps.busy = false
    await loadApps()
  }
}

export const addApp = (name: string) =>
  change(async () => {
    const made = await store.addApp(name.trim())
    clientApps.shown = { id: made.app.id, key: made.key }
  })

export const renameApp = (id: string, name: string) =>
  change(() => store.renameApp(id, name.trim()))

/** A new key for an app, shown once; the old one stops working. */
export const renewKey = (id: string) =>
  change(async () => {
    const made = await store.renewAppKey(id)
    clientApps.shown = { id, key: made.key }
  })

export const removeApp = (id: string) =>
  change(async () => {
    await store.removeApp(id)
    if (clientApps.shown?.id === id) clientApps.shown = null
  })

/** The apps a skill is offered to. */
export const appsOfSkill = (skill: string): store.ClientApp[] =>
  (clientApps.list ?? []).filter((app) => app.skills.includes(skill))

/** Offers a skill to an app, or takes it back. */
export function offerSkill(skill: string, app: string, offered: boolean) {
  const others = appsOfSkill(skill)
    .map((a) => a.id)
    .filter((id) => id !== app)
  return change(() => store.putSkillApps(skill, offered ? [...others, app] : others))
}

/** When an app last brought its key, in words. */
export function lastUsedText(app: store.ClientApp): string {
  if (app.lastUsed === null) return 'Never used'
  return 'Last used ' + new Date(app.lastUsed).toLocaleString()
}
