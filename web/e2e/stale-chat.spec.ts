// A page left open on a chat that another page adds to. When it comes back in front it shows
// what was added, and follows a reply being written there, so that its next question follows
// the chat's end and doesn't start a branch beside it. What the user was doing on the page stays
// as it was: a message half written, a question being changed, the place they read at.
import type { BrowserContext, Page } from '@playwright/test'
import { lastReply } from './chat'
import { expect, test } from './fixtures'
import {
  TEXT_MODEL,
  chooseModel,
  openConversation,
  savedLine,
  seedConversations,
  seedLine,
  send,
} from './helpers'

/** The window gets focus, as when the user comes back to it. In headless Chromium a second page
 * coming to the front doesn't reliably tell the first, so the test does. */
const comeBack = (page: Page) => page.evaluate(() => window.dispatchEvent(new Event('focus')))

/** A second page on the same server, as another device has, with chat `title` open. */
async function otherPage(context: BrowserContext, app: string, title: string) {
  const other = await context.newPage()
  await other.goto(app)
  await openConversation(other, title)
  return other
}

/** Asks on `page`, and waits for the reply to be written to its end. */
async function askAndWait(page: Page, text: string) {
  await send(page, text)
  await expect(page.getByText(text, { exact: true })).toBeVisible()
  await expect(lastReply(page)).toContainText('Hello there!')
  await expect(page.getByRole('button', { name: 'Stop' })).toHaveCount(0)
}

/** A message of forty paragraphs, far taller than the page. */
const long = (what: string) =>
  Array.from({ length: 40 }, (_, k) => `${what}, paragraph ${k}.`).join('\n\n')

/** The stored chat's shown branch, from its first message to its last, and how many messages
 * the chat has in all: more than the branch holds when some are on a branch beside it. */
async function storedLine(app: string) {
  const { leaf, messages } = await savedLine(app)
  const byId = new Map(messages.map((m) => [m.id, m]))
  const line: string[] = []
  for (let at = byId.get(leaf ?? ''); at; at = byId.get(at.parent ?? '')) line.unshift(at.content)
  return { line, messages: messages.length }
}

test('a page left open shows what another page added, and its next question follows that', async ({
  page,
  context,
  app,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await seedLine(app)
  await page.goto(app)
  await openConversation(page, 'Line')
  await expect(page.getByText('A wren.')).toBeVisible()
  // a message half written here
  const box = page.getByPlaceholder('Write a message...')
  await box.fill('And from the desk')

  const other = await otherPage(context, app, 'Line')
  await askAndWait(other, 'From the phone')

  // this page knows nothing of it until it comes back in front
  await expect(page.getByText('From the phone')).toHaveCount(0)
  await comeBack(page)
  await expect(page.getByText('From the phone', { exact: true })).toBeVisible()
  await expect(lastReply(page)).toContainText('Hello there!')
  await expect(box).toHaveValue('And from the desk')

  await box.press('Enter')
  await expect(page.getByText('And from the desk', { exact: true })).toBeVisible()
  await expect(page.getByText('Hello there!')).toHaveCount(2)
  // one line of messages: none beside another
  await expect
    .poll(() => storedLine(app))
    .toEqual({
      line: [
        'Name a bird',
        'A robin.',
        'Another',
        'A wren.',
        'From the phone',
        'Hello there!',
        'And from the desk',
        'Hello there!',
      ],
      messages: 8,
    })
})

test('a reply being written for another page is followed once this one comes back', async ({
  page,
  context,
  app,
  flm,
}) => {
  // still being written until it is stopped below
  flm.hold()
  await chooseModel(app, TEXT_MODEL)
  await seedLine(app)
  await page.goto(app)
  await openConversation(page, 'Line')
  await expect(page.getByText('A wren.')).toBeVisible()

  const other = await otherPage(context, app, 'Line')
  await send(other, 'a slow one')
  await expect(lastReply(other)).toContainText('xxx')
  flm.trickle()

  await comeBack(page)
  await expect(page.getByText('a slow one', { exact: true })).toBeVisible()
  await expect(lastReply(page)).toContainText('xxx')
  // followed as this page's own: it can be stopped from here
  await page.getByRole('button', { name: 'Stop' }).click()
  for (const each of [page, other]) await expect(each.getByText('Stopped.')).toBeVisible()
})

test('what was added arrives under a reader further up the thread, who stays there', async ({
  page,
  context,
  app,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await seedConversations(app, [
    {
      id: 'long',
      title: 'Long',
      created: 1,
      messages: [
        { role: 'user', content: 'The first question' },
        { role: 'assistant', content: long('The first answer') },
        { role: 'user', content: 'The second question' },
        { role: 'assistant', content: long('The second answer') },
      ],
    },
  ])
  await page.goto(app)
  await openConversation(page, 'Long')
  const end = page.getByText('The second answer, paragraph 39.')
  await expect(end).toBeInViewport()
  // up to the chat's start, with the wheel
  await end.hover()
  const first = page.getByText('The first question')
  await expect(async () => {
    await page.mouse.wheel(0, -4000)
    await expect(first).toBeInViewport({ timeout: 500 })
  }).toPass()

  const other = await otherPage(context, app, 'Long')
  await askAndWait(other, 'From the phone')

  await comeBack(page)
  const added = page.getByText('From the phone', { exact: true })
  await expect(added).toBeAttached()
  await expect(lastReply(page)).toContainText('Hello there!')
  // drawn at the end, out of sight: the reader is where they were
  await expect(first).toBeInViewport()
  await expect(added).not.toBeInViewport()
  await page.getByRole('button', { name: 'Go to the end' }).click()
  await expect(lastReply(page)).toBeInViewport()
})

test('a question being changed stays open, with what was typed, as the rest arrives', async ({
  page,
  context,
  app,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await seedLine(app)
  await page.goto(app)
  await openConversation(page, 'Line')
  const question = page.getByText('Another', { exact: true })
  await question.hover()
  await page.getByTitle('Edit the message').last().click()
  const editor = page.getByRole('textbox', { name: 'Edit the message' })
  await editor.fill('Another, of the garden')

  const other = await otherPage(context, app, 'Line')
  await askAndWait(other, 'From the phone')

  await comeBack(page)
  await expect(page.getByText('From the phone', { exact: true })).toBeAttached()
  await expect(editor).toHaveValue('Another, of the garden')
  await expect(editor).toBeInViewport()
  await expect(editor).toBeFocused()
})

test('a new chat, which the server doesn’t have yet, is left alone', async ({ page, app }) => {
  await chooseModel(app, TEXT_MODEL)
  const asked: string[] = []
  await page.goto(app)
  const box = page.getByPlaceholder('Write a message...')
  await box.fill('Not sent yet')
  page.on('request', (request) => {
    if (request.url().includes('/store/conversations/')) asked.push(request.url())
  })
  // the list of chats is read again, which says the page heard it come back
  const list = page.waitForResponse((response) => response.url().endsWith('/store/conversations'))
  await comeBack(page)
  await list
  await expect(box).toHaveValue('Not sent yet')
  expect(asked).toEqual([])
})
