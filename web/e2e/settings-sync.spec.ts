// The settings are one value on the server, for every page and device. A page sends only what
// it changed, so one left open doesn't put back what another page changed since; and it reads
// them again when its window is back in front.
import type { Page, Request } from '@playwright/test'
import { expect, test } from './fixtures'
import {
  TEXT_MODEL,
  chooseModel,
  openConversation,
  seedConversations,
  storeRequest,
} from './helpers'
import { storedSettings } from './saved'

/** The window gets focus, as when the user comes back to it. In headless Chromium a second page
 * coming to the front doesn't reliably tell the first, so the test does. */
const focus = (page: Page) => page.evaluate(() => window.dispatchEvent(new Event('focus')))

const readsSettings = (request: Request) =>
  request.method() === 'GET' && request.url().endsWith('/store/settings')

/** The user comes back to the window, and the page reads the settings again. It doesn't while a
 * change of its own is still being saved, and the server may have that before the page has heard
 * so: then the user comes back once more. */
async function comeBack(page: Page) {
  await expect(async () => {
    await Promise.all([page.waitForRequest(readsSettings, { timeout: 500 }), focus(page)])
  }).toPass()
}

/** The limit the tests change: how long a deleted chat waits in the bin, 3 days unless set. */
const binDays = (page: Page) => page.getByLabel(/Deleted chats stay in the bin/)

/** Sets the limit on `page`, which shows Settings' General card. */
async function setBinDays(page: Page, days: string) {
  await binDays(page).fill(days)
  await binDays(page).blur()
}

test('a page left open keeps a limit changed on another page, and shows it once back in front', async ({
  page,
  context,
  app,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(`${app}/#settings/general`)
  await expect(binDays(page)).toHaveValue('3')

  const other = await context.newPage()
  await other.goto(`${app}/#settings/general`)
  await setBinDays(other, '7')
  await expect.poll(async () => (await storedSettings(app)).binDays).toBe(7)

  // this page still shows the old limit, and changes a setting of its own
  await expect(binDays(page)).toHaveValue('3')
  await page.getByRole('button', { name: 'Light', exact: true }).click()
  await expect.poll(async () => (await storedSettings(app)).theme).toBe('light')
  expect(await storedSettings(app)).toMatchObject({ binDays: 7, model: TEXT_MODEL })

  await comeBack(page)
  await expect(binDays(page)).toHaveValue('7')
  // and the other page, back in front, has this one's theme
  await comeBack(other)
  await expect(other.getByRole('button', { name: 'Light', exact: true })).toHaveAttribute(
    'aria-pressed',
    'true',
  )
  // reading them wrote nothing back
  expect(await storedSettings(app)).toMatchObject({ binDays: 7, theme: 'light', model: TEXT_MODEL })
})

test('viewing another chat on a page left open doesn’t put an old limit back', async ({
  page,
  context,
  app,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await seedConversations(app, [
    { id: 'alpha', title: 'Alpha', created: 1, messages: [{ role: 'user', content: 'In alpha' }] },
    { id: 'beta', title: 'Beta', created: 2, messages: [{ role: 'user', content: 'In beta' }] },
  ])
  await page.goto(app)
  await openConversation(page, 'Alpha')
  await expect(page.getByText('In alpha')).toBeVisible()
  await expect.poll(async () => (await storedSettings(app)).recentChats).toEqual(['alpha'])

  const other = await context.newPage()
  await other.goto(`${app}/#settings/general`)
  await setBinDays(other, '7')
  await expect.poll(async () => (await storedSettings(app)).binDays).toBe(7)

  // a chat viewed is noted in the settings, unasked
  await openConversation(page, 'Beta')
  await expect(page.getByText('In beta')).toBeVisible()
  await expect.poll(async () => (await storedSettings(app)).recentChats).toEqual(['beta', 'alpha'])
  expect((await storedSettings(app)).binDays).toBe(7)
})

test('a change that couldn’t be saved outlasts a look at the server, and goes with the next one', async ({
  page,
  app,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(`${app}/#settings/general`)
  let unreachable = true
  await page.route('**/store/settings', async (route) => {
    if (unreachable && route.request().method() === 'PATCH') await route.abort('connectionrefused')
    else await route.continue()
  })
  const light = page.getByRole('button', { name: 'Light', exact: true })
  await light.click()
  await expect(page.getByText(/Couldn’t save settings/)).toBeVisible()

  // another page sets a limit, and the theme too
  await storeRequest(app, '/settings', 'PATCH', { binDays: 7, theme: 'dark' })
  // back in front, with its own change still unsent: the list of chats is read again, the
  // settings are not, as the server's are the older ones
  const reads: string[] = []
  page.on('request', (request) => {
    if (readsSettings(request)) reads.push(request.url())
  })
  const list = page.waitForResponse((response) => response.url().endsWith('/store/conversations'))
  await focus(page)
  await list
  expect(reads).toEqual([])
  await expect(light).toHaveAttribute('aria-pressed', 'true')
  await expect(binDays(page)).toHaveValue('3')

  // the next change takes the unsent one with it, and leaves the other page's limit alone
  unreachable = false
  await page.getByRole('button', { name: 'Hidden', exact: true }).click()
  await expect.poll(async () => (await storedSettings(app)).mascot).toBe(false)
  expect(await storedSettings(app)).toMatchObject({ theme: 'light', binDays: 7, model: TEXT_MODEL })
  await expect(page.getByText(/Couldn’t save settings/)).toHaveCount(0)

  // with nothing unsent, the limit is read
  await comeBack(page)
  await expect(binDays(page)).toHaveValue('7')
  await expect(light).toHaveAttribute('aria-pressed', 'true')
})
