import { expect, test } from 'vitest'
import { SettingsSync } from './settings-sync'

interface Some {
  theme: string
  binDays: number
  model: string | null
  recent: string[]
}

const opened: Some = { theme: 'dark', binDays: 3, model: 'qwen', recent: ['a'] }

test('a write sends only what changed, each key with its whole value', () => {
  const sync = new SettingsSync(opened)
  expect(sync.unsent()).toBeNull()
  // a list with the same in it is no change
  expect(sync.changed({ ...opened, recent: ['a'] })).toEqual([])
  expect(sync.changed({ ...opened, theme: 'light', recent: ['b', 'a'] })).toEqual([
    'theme',
    'recent',
  ])
  expect(sync.unsent()?.values).toEqual({ theme: 'light', recent: ['b', 'a'] })
})

test('a setting cleared is sent as null: a value, not a key left out', () => {
  const sync = new SettingsSync(opened)
  sync.changed({ ...opened, model: null })
  expect(sync.unsent()?.values).toEqual({ model: null })
  expect(JSON.stringify(sync.unsent()?.values)).toBe('{"model":null}')
})

test('a replaced write keeps the earlier write’s keys', () => {
  const sync = new SettingsSync(opened)
  // a first write is queued for the theme, and replaced before it is sent
  sync.changed({ ...opened, theme: 'light' })
  sync.changed({ ...opened, theme: 'light', binDays: 7 })
  const second = sync.unsent()!
  expect(second.values).toEqual({ theme: 'light', binDays: 7 })
  sync.saved(second)
  expect(sync.pending).toBe(false)
  expect(sync.unsent()).toBeNull()
})

test('a write that fails leaves its keys unsent, for the next try', () => {
  const sync = new SettingsSync(opened)
  sync.changed({ ...opened, theme: 'light' })
  // taken, and never saved
  sync.unsent()
  expect(sync.pending).toBe(true)
  sync.changed({ ...opened, theme: 'light', binDays: 7 })
  expect(sync.unsent()?.values).toEqual({ theme: 'light', binDays: 7 })
})

test('a key changed again while its write is on its way stays unsent', () => {
  const sync = new SettingsSync(opened)
  sync.changed({ ...opened, theme: 'light', binDays: 7 })
  const first = sync.unsent()!
  sync.changed({ ...opened, theme: 'dark', binDays: 7 })
  sync.saved(first)
  // the server has the first theme, not the one chosen since
  expect(sync.unsent()?.values).toEqual({ theme: 'dark' })
})

test('a load doesn’t write back', () => {
  const sync = new SettingsSync(opened)
  const taken = sync.loaded({ ...opened, binDays: 7, recent: ['c'] }, sync.mark)
  // only what differs is taken
  expect(taken).toEqual({ binDays: 7, recent: ['c'] })
  // the page's settings with it are what was seen: nothing to send
  expect(sync.changed({ ...opened, ...taken })).toEqual([])
  expect(sync.pending).toBe(false)
})

test('a load doesn’t overwrite an unsent change', () => {
  const sync = new SettingsSync(opened)
  const mine = { ...opened, theme: 'light' }
  sync.changed(mine)
  const taken = sync.loaded({ ...opened, binDays: 7 }, sync.mark)
  // the server's older theme is left, the other page's limit taken
  expect(taken).toEqual({ binDays: 7 })
  expect(sync.changed({ ...mine, ...taken })).toEqual([])
  expect(sync.unsent()?.values).toEqual({ theme: 'light' })
})

test('a load begun before a change leaves that key alone, even once the change is saved', () => {
  const sync = new SettingsSync(opened)
  const began = sync.mark
  // changed and saved while the read was on its way: the read holds the value from before
  sync.changed({ ...opened, theme: 'light' })
  sync.saved(sync.unsent()!)
  expect(sync.loaded({ ...opened, binDays: 7 }, began)).toEqual({ binDays: 7 })
  // a read begun after it is as new as the change
  expect(sync.loaded({ ...opened, theme: 'dark', binDays: 7 }, sync.mark)).toEqual({
    theme: 'dark',
  })
})
