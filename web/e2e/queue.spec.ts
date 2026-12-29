// Messages written while Nektar answers wait in their branch's queue, under the reply. Enter has one
// steer the reply, which takes it up between its tool calls; with Ctrl+Enter, or when the reply
// calls no more tools, it is sent after the reply, one after another. Escape (or the stop button) stops the reply and holds its
// queue; a queued message can be sent at will, edited, or removed.
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { Page } from '@playwright/test'
import { podmanState } from './backend'
import type { FakeFlm } from './fake-flm'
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
import { repliesSaved } from './saved'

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
  flm.hold()
  await send(page, 'a slow one')
  await expect(lastReply(page).locator('.md')).toContainText('xxx')
  await expect(page.locator('.dock .hint')).toContainText(
    'Enter to steer · Ctrl+Enter to send after · Esc to stop',
  )

  await send(page, 'and then?')
  await expect(queued(page)).toHaveCount(1)
  await expect(queued(page)).toContainText('and then?')
  await expect(queued(page)).toContainText('At the next step')
  // the reply goes on, and the stop button is still there beside the box
  await expect(page.getByRole('button', { name: 'Stop' })).toBeVisible()
  await expect(userTexts(page)).toHaveCount(1)
  flm.release()

  // sent once the reply is done, and answered
  await expect(userTexts(page)).toHaveCount(2)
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
  flm.hold()
  await send(page, 'a slow one')
  await expect(lastReply(page).locator('.md')).toContainText('xxx')
  await send(page, 'first')
  await send(page, 'second')
  await expect(queued(page)).toHaveCount(2)

  await page.keyboard.press('Escape')
  await expect(lastReply(page)).toContainText('Stopped.')
  await expect(queued(page).filter({ hasText: 'Waiting' })).toHaveCount(2)
  await expect(page.locator('.queued__held')).toContainText('Stopped: the queued messages wait.')
  flm.release()

  // Send: that one goes, alone, after the stopped reply
  await queued(page).filter({ hasText: 'second' }).getByTitle('Send it now').click()
  await expect(userTexts(page)).toHaveCount(2)
  await expect(userTexts(page).last()).toHaveText('second')
  await expect(page.locator('.msg-asst')).toHaveCount(2)
  await expect(lastReply(page).locator('.msg-stats')).toBeVisible()
  await expect(queued(page)).toHaveCount(1)
  await expect(queued(page)).toContainText('first')
  await expect(queued(page)).toContainText('Waiting')

  // Resume: the rest go on
  await page.getByRole('button', { name: 'Resume' }).click()
  await expect(userTexts(page)).toHaveCount(3)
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
  flm.hold()
  await send(page, 'a slow one')
  await expect(lastReply(page).locator('.md')).toContainText('xxx')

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
  flm.release()

  // the reply in the other chat ends, then this one is sent here, as the page shows it
  await expect(userTexts(page)).toHaveCount(2)
  await expect(userTexts(page).last()).toHaveText('meanwhile, edited')
  await expect(lastReply(page).locator('.md')).toHaveText('Hello there!')
  await expect(queued(page)).toHaveCount(0)
  await expect.poll(() => savedMessages(app, 'a slow one')).toHaveLength(2)
})

test('a reply joined before the server has saved it never takes another message’s place', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  flm.hold()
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
  // (the reply to it is held too, so it is still being written when the page joins it)
  await queued(page).getByTitle('Send it now').click()

  await expect(userTexts(page)).toHaveCount(2)
  await expect(userTexts(page).last()).toHaveText('next one')
  expect(served).toBe(2)
  await expect(page.locator('.msg-asst').first()).toContainText('Stopped.')
  flm.release()
  await expect(lastReply(page).locator('.md')).toHaveText('x'.repeat(200))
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
  let arrive!: () => void
  const late = new Promise<void>((resolve) => (arrive = resolve))
  await page.route('**/queue', async (route) => {
    if (route.request().method() === 'POST') await late
    await route.continue()
  })
  flm.replyPieces = ['one ', 'two ', 'three']
  flm.hold(1)
  await send(page, 'First question')
  await expect(lastReply(page)).toContainText('one')
  flm.replyPieces = null
  await send(page, 'Second question')
  await expect(queued(page)).toHaveCount(1)
  const readAgain = page.waitForResponse((r) => r.url().includes('/queue?conversation='))
  flm.release()
  await readAgain
  await expect(page.getByRole('button', { name: 'Stop' })).toHaveCount(0)
  await expect(queued(page)).toHaveCount(1)
  arrive()

  await expect(userTexts(page)).toHaveCount(2)
  await expect(userTexts(page).last()).toHaveText('Second question')
  await expect(page.locator('.msg-asst')).toHaveCount(2)
  await expect(lastReply(page).locator('.msg-stats')).toBeVisible()
  await expect(queued(page)).toHaveCount(0)
})

test('a queue outlasts a reload', async ({ page, app, flm }) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  flm.hold()
  await send(page, 'a slow one')
  await expect(lastReply(page).locator('.md')).toContainText('xxx')
  await send(page, 'after the reload')
  await expect(queued(page)).toHaveCount(1)
  await expect.poll(() => savedMessages(app, 'a slow one')).toHaveLength(2)
  await expect.poll(async () => (await getQueue(app)).length).toBe(1)

  await page.reload()
  await openConversation(page, 'a slow one')
  await expect(queued(page)).toContainText('after the reload')
  flm.release()
  await expect(userTexts(page)).toHaveCount(2)
  await expect(userTexts(page).last()).toHaveText('after the reload')
  await expect(queued(page)).toHaveCount(0)
})

test.describe('on a touchscreen', () => {
  test.use({ viewport: { width: 375, height: 812 }, hasTouch: true, isMobile: true })

  test('the send button queues beside the stop button', async ({ page, app, flm }) => {
    await chooseModel(app, TEXT_MODEL)
    await page.goto(app)
    const box = page.getByPlaceholder('Write a message...')
    flm.hold()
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
    flm.release()
    await expect(userTexts(page)).toHaveCount(2)
  })
})

test('an edit written while Nektar answers waits in the queue, then is sent as a new version', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  flm.hold()
  await send(page, 'a slow one')
  await expect(lastReply(page).locator('.md')).toContainText('xxx')

  const question = page.locator('.turn-user').first()
  await question.getByTitle('Edit the message').click()
  const box = page.getByRole('textbox', { name: 'Edit the message' })
  await box.fill('a quick one')
  // only sent again, later: its text can't change under the reply being written
  await expect(page.getByRole('button', { name: 'Save', exact: true })).toBeDisabled()
  await page.getByRole('button', { name: 'Save and queue' }).click()
  await expect(queued(page)).toHaveCount(1)
  await expect(queued(page)).toContainText('New version of “a slow one”')
  await expect(queued(page)).toContainText('a quick one')
  await expect.poll(async () => (await getQueue(app)).length).toBe(1)

  // Edit takes it back into its question's box, with the queued text
  await queued(page).getByTitle("Edit: back into its question's box").click()
  await expect(queued(page)).toHaveCount(0)
  await expect(box).toHaveValue('a quick one')
  await box.fill('a quick one, please')
  await box.press('Control+Enter')
  await expect(queued(page)).toContainText('a quick one, please')
  await expect(page.getByRole('button', { name: 'Stop' })).toBeVisible()
  flm.release()

  // sent once the reply is done, beside the question it edits, and shown in its place
  await expect(userTexts(page).first()).toHaveText('a quick one, please')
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

test.describe('a reply that runs code', () => {
  test.use({ podman: true })

  const box = (page: Page) => page.getByPlaceholder('Write a message...')

  /** Asks for a reply whose model runs code that ends once `go` is called. */
  async function runsCode(page: Page, app: string, flm: FakeFlm) {
    const out = test.info().outputPath()
    writeFileSync(join(podmanState(test.info().outputPath('backend')), 'image'), '')
    await storeRequest(app, '/settings', 'PUT', { model: TEXT_MODEL, advancedTools: true })
    const gate = join(out, 'go')
    flm.runCall = {
      language: 'python',
      code: `import os, time\nwhile not os.path.exists(${JSON.stringify(gate)}): time.sleep(0.05)\nprint('done')`,
    }
    await page.goto(app)
    // (a touchscreen's Enter makes a new line)
    await box(page).fill('Work on it')
    await page.getByRole('button', { name: 'Send' }).click()
    await expect(lastReply(page)).toContainText('Runs Python')
    // the model answers what comes next in words
    flm.runCall = null
    return { go: () => writeFileSync(gate, '') }
  }

  /** The roles of the shown messages, in order. */
  const shown = (page: Page) =>
    page
      .locator('.thread .msg-user, .thread .msg-asst')
      .evaluateAll((all) => all.map((el) => (el.classList.contains('msg-user') ? 'user' : 'reply')))

  test('Enter steers it: the message shows between what it did before and after', async ({
    page,
    app,
    flm,
  }) => {
    const { go } = await runsCode(page, app, flm)
    await send(page, 'Make it blue')
    await expect(queued(page)).toContainText('At the next step')
    await expect.poll(async () => (await getQueue(app)).length).toBe(1)
    go()

    await expect(userTexts(page)).toHaveCount(2)
    await expect(userTexts(page).last()).toHaveText('Make it blue')
    await expect(queued(page)).toHaveCount(0)
    await expect(lastReply(page).locator('.md')).toHaveText('Hello there!')
    await expect(lastReply(page).locator('.msg-stats')).toBeVisible()
    expect(await shown(page)).toEqual(['user', 'reply', 'user', 'reply'])
    const first = page.locator('.msg-asst').first()
    await expect(first).toContainText('Python')
    await expect(first).not.toContainText('Stopped')
    // the model read it after its tool's result, in the same turn
    expect(flm.last.messages.map((m) => m.role).slice(-3)).toEqual(['assistant', 'tool', 'user'])
    expect(flm.last.messages.at(-1)!.content).toBe('Make it blue')

    // and it is saved so
    await repliesSaved(app, 'Work on it', 2)
    await page.reload()
    await openConversation(page, 'Work on it')
    await expect(userTexts(page)).toHaveCount(2)
    expect(await shown(page)).toEqual(['user', 'reply', 'user', 'reply'])
    await expect(page.locator('.msg-asst').first()).not.toContainText('Stopped')
  })

  test('Ctrl+Enter has a message wait for the reply, and a click changes its mind', async ({
    page,
    app,
    flm,
  }) => {
    const { go } = await runsCode(page, app, flm)
    await box(page).fill('Afterwards')
    await box(page).press('Control+Enter')
    await expect(queued(page)).toContainText('After this reply')
    await send(page, 'Or at once')
    await send(page, 'Or not')
    const orNot = queued(page).filter({ hasText: 'Or not' })
    await expect(orNot).toContainText('At the next step')
    await expect.poll(async () => (await getQueue(app)).length).toBe(3)
    await orNot.getByTitle('Send it after this reply instead').click()
    await expect(orNot).toContainText('After this reply')
    await expect(orNot.getByTitle('Let the reply take it up at its next step')).toBeVisible()
    await expect
      .poll(async () => (await getQueue(app)).map((q) => (q as { steer: boolean }).steer))
      .toEqual([false, true, false])
    go()

    await expect(userTexts(page)).toHaveText(['Work on it', 'Or at once', 'Afterwards', 'Or not'])
    await expect(queued(page)).toHaveCount(0)
    await expect(lastReply(page).locator('.msg-stats')).toBeVisible()
    // the steered turn's last request had only the one that steered it
    const asked = flm.requests.map((r) => r.messages.at(-1)!.content)
    expect(asked).toEqual(['Work on it', 'Or at once', 'Afterwards', 'Or not'])
  })

  test('Send has the reply leave its code and take the message up at once', async ({
    page,
    app,
    flm,
  }) => {
    // the code is never let go
    await runsCode(page, app, flm)
    await box(page).fill('Afterwards')
    await box(page).press('Control+Enter')
    await box(page).fill('Never mind that')
    await box(page).press('Control+Enter')
    await expect(queued(page)).toHaveCount(2)
    await expect.poll(async () => (await getQueue(app)).length).toBe(2)
    await queued(page)
      .filter({ hasText: 'Never mind that' })
      .getByTitle('Send it now')
      .dispatchEvent('click')

    // nothing was stopped but the code: the other message goes after the reply
    await expect(userTexts(page)).toHaveText(['Work on it', 'Never mind that', 'Afterwards'])
    await expect(queued(page)).toHaveCount(0)
    await expect(page.locator('.queued__held')).toHaveCount(0)
    await expect(lastReply(page).locator('.msg-stats')).toBeVisible()
    const steered = page.locator('.msg-asst').first()
    await expect(steered).toContainText('1 step')
    await expect(steered).not.toContainText('Stopped.')
    expect(await shown(page)).toEqual(['user', 'reply', 'user', 'reply', 'user', 'reply'])
  })

  test('a page opened again while the steered reply goes on follows it', async ({
    page,
    app,
    flm,
  }) => {
    const { go } = await runsCode(page, app, flm)
    flm.hold()
    await send(page, 'a slow one now')
    await expect.poll(async () => (await getQueue(app)).length).toBe(1)
    go()
    await expect(userTexts(page)).toHaveCount(2)
    await expect(lastReply(page).locator('.md')).toContainText('xxx')
    await expect.poll(() => savedMessages(app, 'Work on it')).toHaveLength(4)

    await page.reload()
    await openConversation(page, 'Work on it')
    await expect(page.getByRole('button', { name: 'Stop' })).toBeVisible()
    await expect(lastReply(page).locator('.md')).toContainText('xxx')
    expect(await shown(page)).toEqual(['user', 'reply', 'user', 'reply'])
    flm.release()
    await expect(lastReply(page).locator('.md')).toHaveText('x'.repeat(200))
    await expect(lastReply(page).locator('.msg-stats')).toBeVisible()
    await expect(page.locator('.msg-asst').first()).toContainText('Python')
  })

  test('a queued message shows right under a short reply, and the thread stays still', async ({
    page,
    app,
    flm,
  }) => {
    await runsCode(page, app, flm)
    /** where the thread is, and the newest queued message under the reply's steps */
    const places = () =>
      page.locator('.stage').evaluate((stage) => {
        const at = (selector: string) =>
          [...stage.querySelectorAll(selector)].at(-1)?.getBoundingClientRect()
        const box = stage.getBoundingClientRect()
        const [reply, message] = [at('.msg-asst'), at('.queued__turn')]
        return {
          top: stage.scrollTop,
          height: stage.scrollHeight,
          under: message && reply ? message.top - reply.bottom : null,
          inSight: message ? message.top >= box.top && message.bottom <= box.bottom : null,
        }
      })
    const before = await places()
    await send(page, 'Make it blue')
    await expect(queued(page)).toContainText('At the next step')
    const after = await places()
    expect(after.inSight).toBe(true)
    expect(after.under).toBeLessThan(40)
    expect([after.top, after.height]).toEqual([before.top, before.height])

    // nor does it move as the message goes
    await queued(page).getByTitle('Remove it').click()
    await expect(queued(page)).toHaveCount(0)
    const gone = await places()
    expect([gone.top, gone.height]).toEqual([before.top, before.height])
  })

  test.describe('at a phone’s width', () => {
    test.use({ viewport: { width: 375, height: 812 }, hasTouch: true, isMobile: true })

    test('the send button steers, and the message’s actions fit', async ({ page, app, flm }) => {
      const { go } = await runsCode(page, app, flm)
      await box(page).fill('Make it blue')
      await page.getByRole('button', { name: 'Queue the message' }).click()
      await expect(queued(page)).toContainText('At the next step')
      await expect(queued(page).getByTitle('Send it after this reply instead')).toBeVisible()
      const wide = await page.evaluate(() => document.documentElement.scrollWidth)
      expect(wide).toBeLessThanOrEqual(375)
      await expect.poll(async () => (await getQueue(app)).length).toBe(1)
      go()
      await expect(userTexts(page)).toHaveText(['Work on it', 'Make it blue'])
      await expect(lastReply(page).locator('.md')).toHaveText('Hello there!')
    })
  })
})
