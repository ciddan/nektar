import { expect, test } from './fixtures'
import {
  TEXT_MODEL,
  chooseModel,
  lastReply,
  openConversation,
  savedLine,
  savedMessages,
  seedLine,
  send,
  storeRequest,
} from './helpers'

test('the sidebar sees a chat made in another tab and searches its messages', async ({
  context,
  page,
  app,
}) => {
  await chooseModel(app, TEXT_MODEL)
  const other = await context.newPage()
  await other.goto(app)
  await page.goto(app)
  await send(page, 'Shared conversation')
  await expect(lastReply(page)).toContainText('Hello there!')
  await expect.poll(async () => (await savedMessages(app, 'Shared conversation')).length).toBe(2)

  await other.bringToFront()
  // Trigger focus explicitly in headless browsers, which need not blur the other page.
  await other.evaluate(() => window.dispatchEvent(new Event('focus')))
  await other.getByTitle('Conversations').click()
  await expect(other.locator('.navsession', { hasText: 'Shared conversation' })).toBeVisible()
  const query = other.getByPlaceholder('Search conversations')
  await query.fill('Hello there')
  await expect(other.locator('.navsession')).toHaveText([/Shared conversation/])
  await query.fill('absent')
  await expect(other.getByText('No conversations')).toBeVisible()
  await query.clear()
  await other.getByTitle('Conversations').click()
  await openConversation(other, 'Shared conversation')
  await expect(lastReply(other)).toContainText('Hello there!')
  await other.getByTitle('Rename the conversation').click()
  const name = other.getByRole('textbox', { name: 'Conversation title' })
  await name.fill('Renamed conversation')
  await name.press('Enter')
  await expect.poll(async () => (await savedMessages(app, 'Renamed conversation')).length).toBe(2)

  await page.reload()
  await openConversation(page, 'Renamed conversation')
  await expect(lastReply(page)).toContainText('Hello there!')
})

test('a failed save stays in the page and can be retried', async ({ page, app }) => {
  await seedLine(app)
  await page.goto(app)
  await openConversation(page, 'Line')
  let fail = true
  await page.route('**/store/conversations/*/messages/*', async (route) => {
    // the edited reply's save fails
    if (fail && route.request().method() === 'PUT') {
      await route.fulfill({ status: 500, json: { error: 'Could not write the message.' } })
    } else await route.continue()
  })
  await lastReply(page).getByTitle('Edit the reply').click()
  const box = page.getByRole('textbox', { name: 'Edit the reply' })
  await box.fill('A wren, kept.')
  await box.press('Control+Enter')
  await expect(
    page.getByRole('status').filter({ hasText: 'Couldn’t save the conversation' }),
  ).toBeVisible()
  await expect(lastReply(page)).toContainText('A wren, kept.')
  const saved = async () => (await savedLine(app)).messages.find((m) => m.id === 'a2')?.content
  expect(await saved()).toBe('A wren.')

  fail = false
  await page.getByRole('button', { name: 'Retry' }).click()
  await expect.poll(saved).toBe('A wren, kept.')
  await expect(page.getByText('Couldn’t save the conversation', { exact: false })).toHaveCount(0)
  await page.reload()
  await openConversation(page, 'Line')
  await expect(lastReply(page)).toContainText('A wren, kept.')
})

test('the theme is present in the served HTML and Monitor saves its tab', async ({ page, app }) => {
  await storeRequest(app, '/settings', 'PUT', { theme: 'light' })
  const raw = await fetch(app)
  expect(await raw.text()).toMatch(/<html [^>]*data-theme="light"/)
  await page.goto(`${app}/#monitor`)
  await page.getByRole('tab', { name: 'Profiling' }).click()
  await expect
    .poll(async () => (await (await storeRequest(app, '/settings')).json()).monitorTab)
    .toBe('profiling')
  await page.reload()
  await expect(page.getByRole('tab', { name: 'Profiling' })).toHaveAttribute(
    'aria-selected',
    'true',
  )
})

test('the Models view opens on the runner it showed last', async ({ page, appWithLlama }) => {
  await page.goto(appWithLlama + '/#models')
  await page.getByRole('button', { name: 'llama.cpp', exact: true }).click()
  await expect(page.getByRole('button', { name: 'Add a model' })).toBeVisible()
  await expect
    .poll(async () => (await (await storeRequest(appWithLlama, '/settings')).json()).modelsRunner)
    .toBe('llama')

  await page.reload()
  await expect(page.getByRole('button', { name: 'llama.cpp', exact: true })).toHaveAttribute(
    'aria-pressed',
    'true',
  )
  await expect(page.getByRole('button', { name: 'Add a model' })).toBeVisible()
})

test('a renamed conversation keeps its new title after a reload', async ({ page, app }) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  await send(page, 'Rename me')
  await expect(lastReply(page)).toContainText('Hello there!')

  await page.getByTitle('Rename the conversation').click()
  const field = page.getByLabel('Conversation title')
  await field.fill('Renamed chat')
  // Escape keeps the old title
  await field.press('Escape')
  await expect(page.getByTitle('Rename the conversation')).toHaveText('Rename me')
  await page.getByTitle('Rename the conversation').click()
  await field.fill('Renamed chat')
  await field.press('Enter')
  await expect(page.getByTitle('Rename the conversation')).toHaveText('Renamed chat')
  await expect.poll(async () => (await savedMessages(app, 'Renamed chat')).length).toBe(2)

  await page.reload()
  await page.getByTitle('Conversations').click()
  await page.locator('.navsession', { hasText: 'Renamed chat' }).click()
  await expect(page.getByTitle('Rename the conversation')).toHaveText('Renamed chat')
})
