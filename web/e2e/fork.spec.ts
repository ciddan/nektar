// Forking a conversation at a message: a new conversation with the shown branch up to the
// message, or from it on, which can start with a summary of the messages before it.
import { SUMMARY } from './fake-flm'
import { expect, test } from './fixtures'
import {
  TEXT_MODEL,
  chooseModel,
  lastReply,
  openConversation,
  savedConversations,
  seedConversations,
  seedLine,
  send,
  storeRequest,
} from './helpers'

interface Saved {
  title: string
  leaf: string | null
  messages: { id: string; parent: string | null; content: string; summary?: string }[]
}

/** The conversation titled `title`, as the server keeps it. */
async function saved(base: string, title: string): Promise<Saved | undefined> {
  const conv = (await savedConversations(base)).find((c) => c.title === title)
  if (!conv) return undefined
  return (await storeRequest(base, '/conversations/' + encodeURIComponent(conv.id))).json()
}

const lineOf = (conv: Saved | undefined) =>
  conv?.messages.map((m) => [m.id, m.parent, m.summary ?? null])

const forkDialog = (page: import('@playwright/test').Page) =>
  page.getByRole('dialog', { name: 'Fork the conversation' })

test('"Up to here" copies the shown branch to the message into a new conversation', async ({
  page,
  app,
  flm,
}) => {
  await seedLine(app)
  await page.goto(app)
  await openConversation(page, 'Line')
  const question = page.locator('.turn-user').nth(1)
  await question.hover()
  await question.getByTitle('Fork the conversation').click()
  const dialog = forkDialog(page)
  await expect(dialog.getByLabel('Up to here')).toBeChecked()
  // the summary is only for a fork from a message
  await expect(dialog.getByLabel('Start with a summary')).toHaveCount(0)
  await dialog.getByRole('button', { name: 'Fork' }).click()
  await expect(dialog).toBeHidden()

  // the fork opens, with the messages up to the question, the summary on the first answer kept
  await expect(page.locator('.msg-user')).toHaveCount(2)
  await expect(page.locator('.msg-asst')).toHaveCount(1)
  await expect(page.locator('.thread')).not.toContainText('A wren.')
  await expect
    .poll(async () => lineOf(await saved(app, 'Line (fork)')))
    .toEqual([
      ['q1', null, null],
      ['a1', 'q1', 'They talked about gardens.'],
      ['q2', 'a1', null],
    ])
  expect((await saved(app, 'Line (fork)'))?.leaf).toBe('q2')
  // the conversation forked stays as it was
  expect((await saved(app, 'Line'))?.messages).toHaveLength(4)
  expect(flm.requests).toHaveLength(0)

  await page.reload()
  await openConversation(page, 'Line (fork)')
  await expect(page.locator('.msg-user').last()).toHaveText('Another')
})

test('"From here" starts with the summary already made of the messages before', async ({
  page,
  app,
  flm,
}) => {
  await seedLine(app)
  await page.goto(app)
  await openConversation(page, 'Line')
  await page.locator('.msg-asst').first().getByTitle('Fork the conversation').click()
  const dialog = forkDialog(page)
  await dialog.getByLabel('From here').check()
  const withSummary = dialog.getByLabel('Start with a summary of the earlier messages')
  await expect(withSummary).toBeChecked()
  await expect(dialog).toContainText('The summary already made of them.')
  await dialog.getByRole('button', { name: 'Fork' }).click()

  await expect(page.locator('.msg-user')).toHaveCount(1)
  await expect(page.locator('.msg-asst').first()).toContainText('A robin.')
  await expect
    .poll(async () => lineOf(await saved(app, 'Line (fork)')))
    .toEqual([
      ['a1', null, 'They talked about gardens.'],
      ['q2', 'a1', null],
      ['a2', 'q2', null],
    ])
  expect(flm.requests).toHaveLength(0)
})

test('"From here" without a summary starts with the message alone', async ({ page, app }) => {
  await seedLine(app)
  await page.goto(app)
  await openConversation(page, 'Line')
  await lastReply(page).getByTitle('Fork the conversation').click()
  const dialog = forkDialog(page)
  await dialog.getByLabel('From here').check()
  await dialog.getByLabel('Start with a summary of the earlier messages').uncheck()
  await dialog.getByRole('button', { name: 'Fork' }).click()
  await expect(page.locator('.msg-user')).toHaveCount(0)
  await expect(lastReply(page)).toContainText('A wren.')
  await expect
    .poll(async () => lineOf(await saved(app, 'Line (fork)')))
    .toEqual([['a2', null, null]])
})

test('the model writes the summary for a fork, and the fork is sent it', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await seedConversations(app, [
    {
      id: 'garden',
      title: 'Garden',
      created: 1,
      messages: [
        { role: 'user', content: 'What grows in shade?' },
        { role: 'assistant', content: 'Ferns and hostas.', finish: 'stop' },
        { role: 'user', content: 'And in sun?' },
        { role: 'assistant', content: 'Lavender.', finish: 'stop' },
      ],
    },
  ])
  await page.goto(app)
  await openConversation(page, 'Garden')
  const question = page.locator('.turn-user').nth(1)
  await question.hover()
  await question.getByTitle('Fork the conversation').click()
  const dialog = forkDialog(page)
  await dialog.getByLabel('From here').check()
  await expect(dialog).toContainText('The model writes it now')
  await dialog.getByLabel('Start with a summary of the earlier messages').check()
  await dialog.getByRole('button', { name: 'Fork' }).click()
  await expect(dialog).toBeHidden()

  // the summary asked for covers only what came before the question
  await expect.poll(() => flm.requests.length).toBe(1)
  const asked = flm.last.messages
  expect(String(asked.at(-1)!.content)).toContain('Summarize the conversation')
  expect(asked.slice(0, -1).map((m) => m.content)).toEqual([
    'What grows in shade?',
    'Ferns and hostas.',
  ])
  await expect
    .poll(async () => lineOf(await saved(app, 'Garden (fork)')))
    .toEqual([
      ['m2', null, SUMMARY],
      ['m3', 'm2', null],
    ])
  // the summary shows above the first message, and the model is sent it
  await expect(page.locator('.msg-user')).toHaveCount(1)
  await expect(page.getByText('Earlier messages summarized')).toBeVisible()
  await send(page, 'And by the pond?')
  await expect.poll(() => flm.requests.length).toBe(2)
  expect(String(flm.last.messages[0]!.content)).toContain(SUMMARY)
  expect(flm.last.messages.slice(1).map((m) => m.content)).toEqual([
    'And in sun?',
    'Lavender.',
    'And by the pond?',
  ])
  await expect.poll(async () => (await saved(app, 'Garden (fork)'))?.messages.length).toBe(4)
})

test('Cancel stops the summary, and nothing is forked', async ({ page, app, flm }) => {
  flm.delay = 3000
  await chooseModel(app, TEXT_MODEL)
  await seedConversations(app, [
    {
      id: 'slow',
      title: 'Slow',
      created: 1,
      messages: [
        { role: 'user', content: 'A slow start' },
        { role: 'assistant', content: 'Indeed.', finish: 'stop' },
        { role: 'user', content: 'Go on' },
      ],
    },
  ])
  await page.goto(app)
  await openConversation(page, 'Slow')
  const question = page.locator('.turn-user').nth(1)
  await question.hover()
  await question.getByTitle('Fork the conversation').click()
  const dialog = forkDialog(page)
  await dialog.getByLabel('From here').check()
  await dialog.getByLabel('Start with a summary of the earlier messages').check()
  await dialog.getByRole('button', { name: 'Fork' }).click()
  await expect(dialog.getByRole('status')).toHaveText('Summarizing the earlier messages')
  await expect(dialog.getByRole('button', { name: 'Fork' })).toBeDisabled()
  await dialog.getByRole('button', { name: 'Cancel' }).click()
  await expect(dialog).toBeHidden()
  await expect.poll(() => flm.disconnects).toBe(1)

  // still the conversation forked, and no other
  await expect(page.locator('.msg-user')).toHaveCount(2)
  expect((await savedConversations(app)).map((c) => c.title)).toEqual(['Slow'])
  // and the message box can send again
  await expect(page.getByText('Nektar is still answering')).toHaveCount(0)
})

test.describe('on a touchscreen', () => {
  test.use({ viewport: { width: 375, height: 812 }, hasTouch: true, isMobile: true })

  test('the fork dialog fits the screen', async ({ page, app }) => {
    await seedLine(app)
    await page.goto(app)
    await page.getByTitle('Conversations').click()
    await page.locator('.navsession', { hasText: 'Line' }).click()
    await page.locator('.turn-user').nth(1).getByTitle('Fork the conversation').click()
    const dialog = forkDialog(page)
    await dialog.getByLabel('From here').check()
    const box = await dialog.boundingBox()
    expect(box!.x).toBeGreaterThanOrEqual(0)
    expect(box!.x + box!.width).toBeLessThanOrEqual(375)
    await dialog.getByRole('button', { name: 'Fork' }).click()
    await expect(page.locator('.msg-user')).toHaveCount(1)
    await expect(page.locator('.msg-user')).toHaveText('Another')
  })
})
