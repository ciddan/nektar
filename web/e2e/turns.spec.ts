// Replies written by the server: they go on, and are saved, whether or not a page follows them.
import type { Page } from '@playwright/test'
import { expect, test } from './fixtures'
import {
  TEXT_MODEL,
  chooseModel,
  lastReply,
  openConversation,
  savedMessages,
  send,
} from './helpers'

const FULL = 'x'.repeat(200)

/** The saved reply of the conversation `title`. */
async function savedReply(app: string, title: string) {
  const messages = (await savedMessages(app, title)) as {
    role: string
    content: string
    finish?: string
  }[]
  return messages.find((m) => m.role === 'assistant')
}

const writing = (page: Page) => page.getByRole('button', { name: 'Stop' })

test('a reply goes on through a reload, and the page shows it being written', async ({
  page,
  app,
  flm,
}) => {
  flm.hold(10)
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  await send(page, 'a slow one')
  await expect(lastReply(page).locator('.md')).toContainText('xxx')
  await page.reload()
  flm.more(20)
  await openConversation(page, 'a slow one')
  // caught up with what was written meanwhile, and following on
  await expect(writing(page)).toBeVisible()
  await expect(lastReply(page).locator('.md')).toHaveText('x'.repeat(30))
  flm.release()
  await expect(lastReply(page).locator('.md')).toHaveText(FULL)
  await expect(writing(page)).toHaveCount(0)
  await expect.poll(async () => (await savedReply(app, 'a slow one'))?.finish).toBe('stop')
  expect((await savedReply(app, 'a slow one'))?.content).toBe(FULL)
  expect(flm.requests.filter((r) => JSON.stringify(r).includes('a slow one'))).toHaveLength(1)
})

test('another page follows the reply being written, and can stop it', async ({
  page,
  context,
  app,
  flm,
}) => {
  flm.hold()
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  await send(page, 'a slow one')
  await expect(lastReply(page).locator('.md')).toContainText('xxx')

  const other = await context.newPage()
  await other.goto(app)
  await openConversation(other, 'a slow one')
  await expect(lastReply(other).locator('.md')).toContainText('xxxxxxxx')
  await other.getByRole('button', { name: 'Stop' }).click()
  for (const each of [page, other]) {
    await expect(lastReply(each)).toContainText('Stopped.')
    await expect(writing(each)).toHaveCount(0)
  }
  await expect.poll(async () => (await savedReply(app, 'a slow one'))?.finish).toBe('aborted')
  const shown = await lastReply(page).locator('.md').textContent()
  expect((await savedReply(app, 'a slow one'))?.content).toBe(shown?.trim())
  await expect.poll(() => flm.disconnects).toBe(1)
})

test('a stream of the reply that drops is followed again from where it was', async ({
  page,
  app,
  flm,
}) => {
  flm.hold()
  await chooseModel(app, TEXT_MODEL)
  let drops = 1
  await page.route('**/turns/*/events', async (route) => {
    if (drops-- > 0) await route.abort('connectionreset')
    else await route.continue()
  })
  await page.goto(app)
  await send(page, 'a slow one')
  // followed again while it is still being written
  await expect(lastReply(page).locator('.md')).toHaveText('x'.repeat(10))
  flm.release()
  await expect(lastReply(page).locator('.md')).toHaveText(FULL)
  await expect(writing(page)).toHaveCount(0)
})

test('a message from a second page waits in its queue for the reply being written', async ({
  page,
  context,
  app,
  flm,
}) => {
  flm.hold()
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  await send(page, 'a slow one')
  await expect(lastReply(page).locator('.md')).toContainText('xxx')
  const other = await context.newPage()
  await other.goto(app)
  // that page doesn't know Nektar is busy: the server says so, and the message is queued
  await send(other, 'Hello')
  await expect(other.locator('.queued__turn')).toContainText('Hello')
  await expect(other.locator('.msg-user')).toHaveCount(0)
  flm.release()
  await expect(lastReply(page).locator('.md')).toHaveText(FULL)
  // then sent, and answered, on that page
  await expect(other.locator('.msg-user')).toHaveText('Hello')
  await expect(lastReply(other).locator('.md')).toHaveText('Hello there!')
  await expect(other.locator('.queued__turn')).toHaveCount(0)
})

test('a reply written again goes on through a reload, beside the one before', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  await send(page, 'a slow one')
  await expect(lastReply(page).locator('.md')).toHaveText(FULL)
  flm.hold()
  await page.getByTitle('Write the reply again').click()
  await expect(lastReply(page).locator('.md')).toContainText('xxx')
  await page.reload()
  await openConversation(page, 'a slow one')
  await expect(writing(page)).toBeVisible()
  flm.release()
  await expect(lastReply(page).locator('.md')).toHaveText(FULL)
  await expect(writing(page)).toHaveCount(0)
  await expect.poll(async () => (await savedMessages(app, 'a slow one')).length).toBe(3)
})
