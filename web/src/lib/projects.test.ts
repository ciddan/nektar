import { afterEach, expect, test, vi } from 'vitest'

const getProjects = vi.hoisted(() => vi.fn())
vi.mock('./store-api', async (actual) => ({ ...(await actual<object>()), getProjects }))

const { loadProjects, projects } = await import('./projects.svelte')
const { settings } = await import('./settings.svelte')

const project = (id: string) => ({ id, name: id, position: 0, created: 1, count: 0 })

afterEach(() => {
  projects.list = []
  settings.openProjects = []
})

test('of two readings of the list, the later one is shown, whichever is answered last', async () => {
  settings.openProjects = ['garden', 'roses']
  let first: (list: object[]) => void = () => {}
  getProjects.mockReturnValueOnce(new Promise((resolve) => (first = resolve)))
  getProjects.mockResolvedValueOnce([project('garden'), project('roses')])
  const readings = [loadProjects(), loadProjects()]
  await readings[1]
  // begun before the roses were made elsewhere
  first([project('garden')])
  await readings[0]
  expect(projects.list.map((p) => p.id)).toEqual(['garden', 'roses'])
  expect(settings.openProjects).toEqual(['garden', 'roses'])
})
