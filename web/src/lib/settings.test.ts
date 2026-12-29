import { expect, test } from 'vitest'
import { fromStored } from './settings.svelte'

test('a choice the page doesn’t know, or something else in its place, is the default', () => {
  const odd = {
    theme: 'sepia',
    workView: 1,
    monitorTab: null,
    filesTile: 'huge',
    imageSafeSearch: 'none',
    memoryApproval: '',
    filesRail: 'yes',
    memories: 0,
    openProjects: 'garden',
  } as unknown as Parameters<typeof fromStored>[0]
  expect(fromStored(odd)).toMatchObject({
    theme: 'dark',
    workView: 'panel',
    monitorTab: 'overview',
    filesTile: 'medium',
    imageSafeSearch: 'moderate',
    memoryApproval: 'outside',
    filesRail: false,
    memories: true,
    openProjects: [],
  })
})

test('a list keeps only its ids', () => {
  const mixed = ['a', 1, null, 'b'] as string[]
  expect(fromStored({ skillsOff: mixed, openProjects: mixed, gitHosts: mixed })).toMatchObject({
    skillsOff: ['a', 'b'],
    openProjects: ['a', 'b'],
    gitHosts: ['a', 'b'],
  })
})

test('the chats last viewed are as many as the limit keeps', () => {
  const recentChats = Array.from({ length: 500 }, (_, n) => `c${n}`)
  const kept = fromStored({ recentChats, recentKept: 12 })
  expect(kept.recentChats).toEqual(recentChats.slice(0, kept.recentKept))
  expect(kept.recentChats?.length).toBeLessThan(500)
})

test('reasoning turned off before there were levels is no reasoning', () => {
  expect(fromStored({ reason: false }).reasoning).toBe('none')
  expect(fromStored({ reason: true }).reasoning).toBe('default')
  // a level chosen since goes before it
  expect(fromStored({ reason: false, reasoning: 'high' }).reasoning).toBe('high')
})

test('a setting the page takes as it comes is left out when the server has none', () => {
  expect(fromStored({})).not.toHaveProperty('model')
  expect(fromStored({ model: 'm' }).model).toBe('m')
})
