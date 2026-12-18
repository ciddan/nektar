import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { ClientApp } from './store-api'

const app = (id: string, skills: string[] = []): ClientApp => ({
  id,
  name: id,
  keyHint: 'ab12',
  created: 1,
  lastUsed: null,
  skills,
})

const server = vi.hoisted(() => ({
  apps: [] as ClientApp[],
  offered: [] as [string, string[]][],
  refuse: '',
}))

vi.mock('./store-api', () => ({
  getApps: async () => server.apps,
  async addApp(name: string) {
    if (server.refuse) throw new Error(server.refuse)
    const made = app(name)
    server.apps = [...server.apps, made]
    return { app: made, key: 'nk_new-key' }
  },
  async renewAppKey(id: string) {
    return { app: server.apps.find((a) => a.id === id), key: 'nk_renewed' }
  },
  async removeApp(id: string) {
    server.apps = server.apps.filter((a) => a.id !== id)
  },
  async putSkillApps(skill: string, apps: string[]) {
    server.offered.push([skill, apps])
    server.apps = server.apps.map((a) => ({
      ...a,
      skills: apps.includes(a.id)
        ? [...new Set([...a.skills, skill])]
        : a.skills.filter((s) => s !== skill),
    }))
  },
}))

const { addApp, appsOfSkill, clientApps, lastUsedText, loadApps, offerSkill, removeApp, renewKey } =
  await import('./client-apps.svelte')

describe('client apps', () => {
  beforeEach(async () => {
    server.apps = [app('Loom', ['portraits']), app('Other')]
    server.offered = []
    server.refuse = ''
    clientApps.shown = null
    clientApps.error = ''
    await loadApps()
  })

  it('shows a new key once, with its app, until dismissed', async () => {
    expect(await addApp('  Phone ')).toBe(true)
    expect(clientApps.shown).toEqual({ id: 'Phone', key: 'nk_new-key' })
    expect(clientApps.list?.map((a) => a.name)).toEqual(['Loom', 'Other', 'Phone'])
    await renewKey('Loom')
    expect(clientApps.shown).toEqual({ id: 'Loom', key: 'nk_renewed' })
    // a deleted app's key goes from view with it
    await removeApp('Loom')
    expect(clientApps.shown).toBeNull()
  })

  it('keeps why a change was refused', async () => {
    server.refuse = 'There is an app named "Loom" already.'
    expect(await addApp('loom')).toBe(false)
    expect(clientApps.error).toBe(server.refuse)
    expect(clientApps.shown).toBeNull()
  })

  it('offers a skill to an app beside those it has, and takes it back from one alone', async () => {
    await offerSkill('portraits', 'Other', true)
    expect(server.offered.at(-1)).toEqual(['portraits', ['Loom', 'Other']])
    expect(appsOfSkill('portraits').map((a) => a.id)).toEqual(['Loom', 'Other'])
    await offerSkill('portraits', 'Loom', false)
    expect(server.offered.at(-1)).toEqual(['portraits', ['Other']])
  })

  it('says when an app last brought its key', () => {
    expect(lastUsedText(app('x'))).toBe('Never used')
    expect(lastUsedText({ ...app('x'), lastUsed: 0 })).toMatch(/^Last used /)
  })
})
