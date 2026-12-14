// How much a chat's model reasons: the levels the model really has, in the message box's + menu,
// kept by each chat; the level a reply was written at, in its stats.
import { FAKE_OPENAI_KEY } from './backend'
import { expect, test } from './fixtures'
import {
  TEXT_MODEL,
  chooseModel,
  lastReply,
  openConversation,
  savedConversations,
  send,
  storeRequest,
} from './helpers'
import type { Page } from '@playwright/test'

/** the + menu's reasoning buttons, the menu opened */
async function levels(page: Page) {
  const menu = page.locator('.composer .pop')
  if (!(await menu.evaluate((pop) => pop.classList.contains('open'))))
    await page.getByRole('button', { name: 'Options' }).click()
  return menu.getByRole('group', { name: 'Reasoning' })
}

const pressed = (group: Awaited<ReturnType<typeof levels>>, name: string) =>
  expect(group.getByRole('button', { name, exact: true })).toHaveAttribute('aria-pressed', 'true')

test('each chat keeps its own level, and a new one starts at the last chosen', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  // Qwen3 thinks, and can be told not to: Off and On, and it's on
  let group = await levels(page)
  await expect(group.getByRole('button')).toHaveText(['Off', 'On'])
  await pressed(group, 'On')
  await group.getByRole('button', { name: 'Off' }).click()
  await page.keyboard.press('Escape')
  await send(page, 'first')
  await expect(lastReply(page).locator('.md')).toHaveText('Hello there!')
  expect(flm.last.think).toBe(false)
  await expect(lastReply(page).locator('.msg-stats')).toContainText('reasoning off')
  await expect
    .poll(async () => (await savedConversations(app)).find((c) => c.title === 'first')?.reasoning)
    .toBe('none')

  // a new chat starts at Off; turned on there, the first stays off
  await page.keyboard.press('Control+Shift+O')
  group = await levels(page)
  await pressed(group, 'Off')
  await group.getByRole('button', { name: 'On' }).click()
  await page.keyboard.press('Escape')
  await send(page, 'second')
  await expect(lastReply(page).locator('.md')).toHaveText('Hello there!')
  expect(flm.last.think).toBe(true)

  await openConversation(page, 'first')
  await pressed(await levels(page), 'Off')
  await openConversation(page, 'second')
  await pressed(await levels(page), 'On')
})

test('the setting from before levels is kept: reasoning off stays off', async ({ page, app }) => {
  await storeRequest(app, '/settings', 'PUT', { model: TEXT_MODEL, reason: false })
  await page.goto(`${app}/#settings`)
  const tile = page.getByRole('button', { name: 'Model', exact: true })
  await expect(tile).toHaveAccessibleDescription(/Reasoning Off/)
  await tile.click()
  const field = page.locator('.field', { hasText: 'Reasoning' })
  await expect(field.getByRole('button', { name: 'Off' })).toHaveAttribute('aria-pressed', 'true')
})

test('a remote model offers the common levels, and says when one isn’t taken', async ({
  page,
  app,
  remoteApi,
}) => {
  await page.goto(app + '#settings/remote-api')
  const card = page.locator('#remote-api')
  await card.getByLabel('Address').fill(remoteApi)
  await card.getByLabel('Address').press('Tab')
  await card.getByLabel('API key').fill(FAKE_OPENAI_KEY)
  await card.getByLabel('API key').press('Tab')
  await expect(card.locator('.status')).toHaveText('127.0.0.1 answers · 3 models')

  await page.goto(app)
  await page.getByRole('button', { name: 'Choose a model' }).click()
  await page.locator('.menu.open .menu__item', { hasText: 'Reasoner-Fake' }).click()
  let group = await levels(page)
  await expect(group.getByRole('button')).toHaveText(['Off', 'Default', 'Low', 'Medium', 'High'])
  await group.getByRole('button', { name: 'High' }).click()
  await page.keyboard.press('Escape')
  await send(page, 'hello')
  await expect(lastReply(page).locator('.md')).toHaveText('Hello from far away')
  await expect(lastReply(page).locator('.msg-stats')).toContainText('reasoning High')

  // it refuses none: the reply comes without a level, and the stats say why
  group = await levels(page)
  await group.getByRole('button', { name: 'Off' }).click()
  await page.keyboard.press('Escape')
  await send(page, 'again')
  await expect(lastReply(page).locator('.md')).toHaveText('Hello from far away')
  await expect(lastReply(page).locator('.msg-stats')).toContainText(
    'Off isn’t taken by this model: sent without a level',
  )
})
