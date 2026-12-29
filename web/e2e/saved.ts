// Waits for the server to have what a page just changed: before the page is loaded again, or
// another reads it. A page shows a change at once and saves it a moment later, so one loaded
// straight after may ask the server before the change is there.
import { expect } from '@playwright/test'
import { savedMessages, storeRequest } from './helpers'

/** The settings as the server has them. */
export const storedSettings = async (base: string) =>
  (await (await storeRequest(base, '/settings')).json()) as Record<string, unknown>

/** Waits until the server has these settings. */
export const settingsSaved = (base: string, settings: Record<string, unknown>) =>
  expect.poll(() => storedSettings(base)).toMatchObject(settings)

/** Waits until the chat `title` has this many replies on the server, each written to its end. */
export const repliesSaved = (base: string, title: string, replies = 1) =>
  expect
    .poll(async () => {
      const messages = (await savedMessages(base, title)) as { role: string; finish?: string }[]
      const ends = messages.filter((m) => m.role === 'assistant').map((m) => m.finish)
      return ends.filter((finish) => finish && finish !== 'running').length
    })
    .toBe(replies)

/** Waits until the server has the skill whose id or name is `skill`, with these fields. */
export const skillSaved = (base: string, skill: string, fields: Record<string, unknown>) =>
  expect
    .poll(async () => {
      const skills = await (await storeRequest(base, '/skills')).json()
      return (skills as { id: string; name: string }[]).find((s) => [s.id, s.name].includes(skill))
    })
    .toMatchObject(fields)
