// Messages written while Nektar answers wait in their branch's queue, under the reply, and the
// server sends them one after another. Escape (or the stop button) stops the reply and holds its
// queue; a queued message can be sent at will, edited, or removed.
import type { Page } from '@playwright/test'
import { expect, test } from './fixtures'
import {
  TEXT_MODEL,
  chooseModel,
  lastReply,
  openConversation,
  savedConversations,
  savedMessages,
  seedConversations,
  send,
  storeRequest,
} from './helpers'

/** The queued messages the server has, of the newest chat. */
async function getQueue(app: string) {
  const [newest] = await savedConversations(app)
  if (!newest) return []
  const response = await fetch(app + '/queue?conversation=' + newest.id, {
    headers: { 'X-Nektar-UI': '1' },
  })
  return (await response.json()) as object[]
}

const queued = (page: Page) => page.locator('.queued__turn')
const userTexts = (page: Page) => page.locator('.msg-user')

test('a message written while Nektar answers waits under the reply, then is sent after it', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  await send(page, 'a slow one')
  await expect(lastReply(page).locator('.md')).toContainText('xxx')
  await expect(page.locator('.dock .hint')).toContainText('Enter to queue · Esc to stop')

  await send(page, 'and then?')
  await expect(queued(page)).toHaveCount(1)
  await expect(queued(page)).toContainText('and then?')
  await expect(queued(page)).toContainText('Queued')
  // the reply goes on, and the stop button is still there beside the box
  await expect(page.getByRole('button', { name: 'Stop' })).toBeVisible()
  await expect(userTexts(page)).toHaveCount(1)
  flm.delay = 2

  // sent once the reply is done, and answered
  await expect(userTexts(page)).toHaveCount(2, { timeout: 15_000 })
  await expect(userTexts(page).last()).toHaveText('and then?')
  await expect(queued(page)).toHaveCount(0)
  await expect(page.locator('.msg-asst')).toHaveCount(2)
  await expect(lastReply(page).locator('.msg-stats')).toBeVisible()
  await expect.poll(() => savedMessages(app, 'a slow one')).toHaveLength(4)
  expect(flm.disconnects).toBe(0)
})

test('Escape holds the queue: Send sends one alone, Resume the rest', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  await send(page, 'a slow one')
  await expect(lastReply(page).locator('.md')).toContainText('xxx')
  await send(page, 'first')
  await send(page, 'second')
  await expect(queued(page)).toHaveCount(2)

  await page.keyboard.press('Escape')
  await expect(lastReply(page)).toContainText('Stopped.')
  await expect(queued(page).filter({ hasText: 'Waiting' })).toHaveCount(2)
  await expect(page.locator('.queued__held')).toContainText('Stopped: the queued messages wait.')
  flm.delay = 2

  // Send: that one goes, alone, after the stopped reply
  await queued(page).filter({ hasText: 'second' }).getByTitle('Send it now').click()
  await expect(userTexts(page)).toHaveCount(2, { timeout: 15_000 })
  await expect(userTexts(page).last()).toHaveText('second')
  await expect(page.locator('.msg-asst')).toHaveCount(2)
  await expect(lastReply(page).locator('.msg-stats')).toBeVisible()
  await expect(queued(page)).toHaveCount(1)
  await expect(queued(page)).toContainText('first')
  await expect(queued(page)).toContainText('Waiting')

  // Resume: the rest go on
  await page.getByRole('button', { name: 'Resume' }).click()
  await expect(userTexts(page)).toHaveCount(3, { timeout: 15_000 })
  await expect(userTexts(page).last()).toHaveText('first')
  await expect(queued(page)).toHaveCount(0)
  await expect(page.locator('.queued__held')).toHaveCount(0)
})

test('a message queued in another chat is sent there, and one can be edited or removed first', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await seedConversations(app, [
    {
      id: 'older',
      title: 'An older chat',
      created: 1,
      messages: [
        { role: 'user', content: 'Earlier message' },
        { role: 'assistant', content: 'Earlier answer', finish: 'stop' },
      ],
    },
  ])
  await page.goto(app)
  await send(page, 'a slow one')
  await expect(lastReply(page).locator('.md')).toContainText('xxx')
  flm.delay = 60

  await page.getByTitle('Conversations').click()
  await page.locator('.navsession', { hasText: 'An older chat' }).click()
  await expect(page.locator('.dock .hint')).toContainText('answering in another chat')
  await expect(page.locator('.send')).toHaveAttribute('title', 'Queue the message')
  await send(page, 'meanwhile')
  await send(page, 'never mind')
  await expect(queued(page)).toHaveCount(2)
  await page.getByTitle('Conversations').click()
  await expect(page.locator('.navsession', { hasText: 'An older chat' })).toContainText('Queued 2')
  await page.getByTitle('Conversations').click()

  // removed, and edited: back in the box, out of the queue, and queued again
  await queued(page).filter({ hasText: 'never mind' }).getByTitle('Remove it').click()
  await expect(queued(page)).toHaveCount(1)
  const box = page.getByPlaceholder('Write a message...')
  await box.fill('x')
  await expect(queued(page).getByTitle('Empty the message box to edit it')).toBeDisabled()
  await box.fill('')
  await queued(page).getByTitle('Edit: back into the message box').click()
  await expect(box).toHaveValue('meanwhile')
  await expect(queued(page)).toHaveCount(0)
  await box.fill('meanwhile, edited')
  await box.press('Enter')
  await expect(queued(page)).toContainText('meanwhile, edited')
  flm.delay = 2

  // the reply in the other chat ends, then this one is sent here, as the page shows it
  await expect(userTexts(page)).toHaveCount(2, { timeout: 20_000 })
  await expect(userTexts(page).last()).toHaveText('meanwhile, edited')
  await expect(lastReply(page).locator('.md')).toHaveText('Hello there!')
  await expect(queued(page)).toHaveCount(0)
  await expect.poll(() => savedMessages(app, 'a slow one')).toHaveLength(2)
})

test('a reply joined before the server has saved it never takes another message’s place', async ({
  page,
  app,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  await send(page, 'a slow one')
  await expect(lastReply(page).locator('.md')).toContainText('xxx')
  await send(page, 'next one')
  await expect(queued(page)).toHaveCount(1)
  await expect.poll(async () => (await getQueue(app)).length).toBe(1)
  await page.keyboard.press('Escape')
  await expect(lastReply(page)).toContainText('Stopped.')
  await expect(queued(page)).toContainText('Waiting')

  // The server lists a queued message's turn a moment before its question and reply are saved:
  // the first reads of the chat after Send are from before them.
  const [saved] = await savedConversations(app)
  const stale = await (await storeRequest(app, '/conversations/' + saved!.id)).json()
  let served = 0
  await page.route(/\/store\/conversations\/[^/?]+$/, async (route) => {
    if (route.request().method() !== 'GET' || served === 2) return route.continue()
    served++
    await route.fulfill({ json: stale })
  })
  await queued(page).getByTitle('Send it now').click()

  await expect(userTexts(page)).toHaveCount(2, { timeout: 15_000 })
  await expect(userTexts(page).last()).toHaveText('next one')
  expect(served).toBe(2)
  await expect(page.locator('.msg-asst').first()).toContainText('Stopped.')
  await expect(lastReply(page).locator('.md')).toHaveText('x'.repeat(200), { timeout: 15_000 })
  await expect(page.locator('.msg-asst')).toHaveCount(2)
})

test('a message queued as the reply ends stays, and is answered, when it reaches the server late', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  // the queued message reaches the server only after the page has read the queue again, as the
  // reply ended
  await page.route('**/queue', async (route) => {
    if (route.request().method() === 'POST') await new Promise((done) => setTimeout(done, 1500))
    await route.continue()
  })
  flm.replyPieces = ['one ', 'two ', 'three']
  flm.delay = 300
  await send(page, 'First question')
  await expect(lastReply(page)).toContainText('one')
  flm.replyPieces = null
  flm.delay = 2
  await send(page, 'Second question')
  await expect(queued(page)).toHaveCount(1)

  await expect(userTexts(page)).toHaveCount(2, { timeout: 15_000 })
  await expect(userTexts(page).last()).toHaveText('Second question')
  await expect(page.locator('.msg-asst')).toHaveCount(2)
  await expect(lastReply(page).locator('.msg-stats')).toBeVisible()
  await expect(queued(page)).toHaveCount(0)
})

test('a queue outlasts a reload', async ({ page, app, flm }) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  await send(page, 'a slow one')
  await expect(lastReply(page).locator('.md')).toContainText('xxx')
  flm.delay = 40
  await send(page, 'after the reload')
  await expect(queued(page)).toHaveCount(1)
  await expect.poll(() => savedMessages(app, 'a slow one')).toHaveLength(2)

  await page.reload()
  await openConversation(page, 'a slow one')
  await expect(queued(page)).toContainText('after the reload')
  flm.delay = 2
  await expect(userTexts(page)).toHaveCount(2, { timeout: 20_000 })
  await expect(userTexts(page).last()).toHaveText('after the reload')
  await expect(queued(page)).toHaveCount(0)
})

test.describe('on a touchscreen', () => {
  test.use({ viewport: { width: 375, height: 812 }, hasTouch: true, isMobile: true })

  test('the send button queues beside the stop button', async ({ page, app, flm }) => {
    await chooseModel(app, TEXT_MODEL)
    await page.goto(app)
    const box = page.getByPlaceholder('Write a message...')
    await box.fill('a slow one')
    await page.getByRole('button', { name: 'Send' }).click()
    await expect(lastReply(page).locator('.md')).toContainText('xxx')
    await expect(page.getByRole('button', { name: 'Stop' })).toBeVisible()
    await expect(page.getByRole('button', { name: 'Queue the message' })).toHaveCount(0)

    await box.fill('next, please')
    await page.getByRole('button', { name: 'Queue the message' }).click()
    await expect(queued(page)).toContainText('next, please')
    // its actions show without hovering
    await expect(queued(page).getByTitle('Send it now')).toBeVisible()
    flm.delay = 2
    await expect(userTexts(page)).toHaveCount(2, { timeout: 15_000 })
  })
})

test('an edit written while Nektar answers waits in the queue, then is sent as a new version', async ({
  page,
  app,
  flm,
}) => {
  flm.delay = 60
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  await send(page, 'a slow one')
  await expect(lastReply(page).locator('.md')).toContainText('xxx')

  // the thread moves as the reply grows: clicked where it is
  const question = page.locator('.turn-user').first()
  await question.getByTitle('Edit the message').dispatchEvent('click')
  const box = page.getByRole('textbox', { name: 'Edit the message' })
  await box.fill('a quick one')
  // only sent again, later: its text can't change under the reply being written
  await expect(page.getByRole('button', { name: 'Save', exact: true })).toBeDisabled()
  await page.getByRole('button', { name: 'Save and queue' }).dispatchEvent('click')
  await expect(queued(page)).toHaveCount(1)
  await expect(queued(page)).toContainText('New version of “a slow one”')
  await expect(queued(page)).toContainText('a quick one')
  await expect.poll(async () => (await getQueue(app)).length).toBe(1)

  // Edit takes it back into its question's box, with the queued text
  await queued(page).getByTitle("Edit: back into its question's box").dispatchEvent('click')
  await expect(queued(page)).toHaveCount(0)
  await expect(box).toHaveValue('a quick one')
  await box.fill('a quick one, please')
  await box.press('Control+Enter')
  await expect(queued(page)).toContainText('a quick one, please')
  await expect(page.getByRole('button', { name: 'Stop' })).toBeVisible()
  flm.delay = 2

  // sent once the reply is done, beside the question it edits, and shown in its place
  await expect(userTexts(page).first()).toHaveText('a quick one, please', { timeout: 15_000 })
  await expect(queued(page)).toHaveCount(0)
  await expect(userTexts(page)).toHaveCount(1)
  await expect(lastReply(page).locator('.msg-stats')).toBeVisible()
  const sent = flm.last.messages.filter((m) => m.role === 'user').map((m) => m.content)
  expect(sent).toEqual(['a quick one, please'])
  const versions = page.locator('.msg-user__actions .branch-switch')
  await expect(versions).toHaveText('2/2')
  await versions.getByTitle('Previous version').click()
  await expect(userTexts(page).first()).toHaveText('a slow one')
  await expect(lastReply(page)).toContainText('xxx')
  await expect.poll(async () => (await getQueue(app)).length).toBe(0)
})
