// Replies written by the server: they go on, and are saved, whether or not a page follows them.
import type { Page } from '@playwright/test'
import { answerOf, lastReply, questionsIn } from './chat'
import { expect, test } from './fixtures'
import { TEXT_MODEL, chooseModel, openConversation, savedMessages, send } from './helpers'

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
  await expect(answerOf(lastReply(page))).toContainText('xxx')
  await page.reload()
  flm.more(20)
  await openConversation(page, 'a slow one')
  // caught up with what was written meanwhile, and following on
  await expect(writing(page)).toBeVisible()
  await expect(answerOf(lastReply(page))).toHaveText('x'.repeat(30))
  flm.release()
  await expect(answerOf(lastReply(page))).toHaveText(FULL)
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
  await expect(answerOf(lastReply(page))).toContainText('xxx')
  flm.trickle()

  const other = await context.newPage()
  await other.goto(app)
  await openConversation(other, 'a slow one')
  await expect(answerOf(lastReply(other))).toContainText('xxxxxxxx')
  // the stop is a while on its way, and words go on arriving meanwhile
  const shown = async (on: Page) => (await answerOf(lastReply(on)).textContent())?.trim() ?? ''
  const written = async () => (await shown(page)).length
  await other.route('**/stop', async (route) => {
    const before = await written()
    await expect.poll(written).toBeGreaterThan(before + 2)
    await route.continue()
  })
  await other.getByRole('button', { name: 'Stop' }).click()
  for (const each of [page, other]) {
    await expect(lastReply(each)).toContainText('Stopped.')
    await expect(writing(each)).toHaveCount(0)
  }
  await expect.poll(async () => (await savedReply(app, 'a slow one'))?.finish).toBe('aborted')
  const saved = (await savedReply(app, 'a slow one'))?.content
  for (const each of [page, other]) expect(await shown(each)).toBe(saved)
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
  await expect(answerOf(lastReply(page))).toHaveText('x'.repeat(10))
  flm.release()
  await expect(answerOf(lastReply(page))).toHaveText(FULL)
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
  await expect(answerOf(lastReply(page))).toContainText('xxx')
  const other = await context.newPage()
  await other.goto(app)
  // that page doesn't know Nektar is busy: the server says so, and the message is queued
  await send(other, 'Hello')
  await expect(other.locator('.queued__turn')).toContainText('Hello')
  await expect(questionsIn(other)).toHaveCount(0)
  flm.release()
  await expect(answerOf(lastReply(page))).toHaveText(FULL)
  // then sent, and answered, on that page
  await expect(questionsIn(other)).toHaveText('Hello')
  await expect(answerOf(lastReply(other))).toHaveText('Hello there!')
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
  await expect(answerOf(lastReply(page))).toHaveText(FULL)
  flm.hold()
  await page.getByTitle('Write the reply again').click()
  await expect(answerOf(lastReply(page))).toContainText('xxx')
  await page.reload()
  await openConversation(page, 'a slow one')
  await expect(writing(page)).toBeVisible()
  flm.release()
  await expect(answerOf(lastReply(page))).toHaveText(FULL)
  await expect(writing(page)).toHaveCount(0)
  await expect.poll(async () => (await savedMessages(app, 'a slow one')).length).toBe(3)
})
