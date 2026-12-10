// Editing a message's text in place: a question saved, or sent again as a new branch beside the
// old one; a reply saved.
import { expect, test } from './fixtures'
import {
  TEXT_MODEL,
  chooseModel,
  lastReply,
  openConversation,
  savedLine,
  seedLine,
} from './helpers'

test('a question is edited in place, Escape keeps it as it was, and nothing is sent', async ({
  page,
  app,
  flm,
}) => {
  await seedLine(app)
  await page.goto(app)
  await openConversation(page, 'Line')
  const question = page.locator('.turn-user').nth(1)
  await question.hover()
  await question.getByTitle('Edit the message').click()
  const box = page.getByRole('textbox', { name: 'Edit the message' })
  await expect(box).toBeFocused()
  await expect(box).toHaveValue('Another')
  await box.fill('Something else')
  await box.press('Escape')
  await expect(box).toHaveCount(0)
  await expect(question.locator('.msg-user')).toHaveText('Another')

  await question.hover()
  await question.getByTitle('Edit the message').click()
  await box.fill('Another one, please')
  await page.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(question.locator('.msg-user')).toHaveText('Another one, please')
  await expect(question.getByText('edited', { exact: true })).toBeVisible()
  await expect
    .poll(async () => (await savedLine(app)).messages.find((m) => m.id === 'q2'))
    .toMatchObject({ parent: 'a1', content: 'Another one, please', edited: expect.any(Number) })
  // still one version, and no reply asked for
  await expect(question.locator('.branch-switch')).toHaveCount(0)
  expect(flm.requests).toHaveLength(0)

  await page.reload()
  await openConversation(page, 'Line')
  await expect(page.locator('.msg-user').nth(1)).toHaveText('Another one, please')
  await expect(page.locator('.turn-user').nth(1).getByText('edited')).toBeVisible()
})

test('a reply is edited in place, with Ctrl+Enter', async ({ page, app }) => {
  await seedLine(app)
  await page.goto(app)
  await openConversation(page, 'Line')
  await lastReply(page).getByTitle('Edit the reply').click()
  const box = page.getByRole('textbox', { name: 'Edit the reply' })
  await expect(box).toHaveValue('A wren.')
  // a reply has no "Save and send"
  await expect(page.getByRole('button', { name: 'Save and send' })).toHaveCount(0)
  await box.fill('A **wren**, small and loud.')
  await box.press('Control+Enter')
  await expect(lastReply(page).locator('.md strong')).toHaveText('wren')
  await expect(lastReply(page).getByText('edited', { exact: true })).toBeVisible()
  await expect
    .poll(async () => (await savedLine(app)).messages.find((m) => m.id === 'a2')?.content)
    .toBe('A **wren**, small and loud.')
})

test('"Save and send" makes a new branch beside the question, and the old one stays', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await seedLine(app)
  await page.goto(app)
  await openConversation(page, 'Line')
  const question = page.locator('.turn-user').nth(1)
  await question.hover()
  await question.getByTitle('Edit the message').click()
  const box = page.getByRole('textbox', { name: 'Edit the message' })
  await box.fill('Name a fish')
  await box.press('Control+Enter')

  await expect.poll(() => flm.requests.length).toBe(1)
  const sent = flm.last.messages
  expect(String(sent[0]!.content)).toContain('They talked about gardens.')
  expect(sent.slice(1).map((m) => [m.role, m.content])).toEqual([
    ['assistant', 'A robin.'],
    ['user', 'Name a fish'],
  ])
  await expect(lastReply(page).locator('.md')).toContainText('Hello there')
  await expect(page.locator('.msg-user').nth(1)).toHaveText('Name a fish')
  const versions = page.locator('.msg-user__actions .branch-switch')
  await expect(versions).toHaveText('2/2')

  // both questions follow the first answer; the shown branch ends with the new reply
  await expect
    .poll(async () => {
      const saved = await savedLine(app)
      return saved.messages.filter((m) => m.parent === 'a1').map((m) => m.content)
    })
    .toEqual(['Another', 'Name a fish'])
  const saved = await savedLine(app)
  const reply = saved.messages.find((m) => m.id === saved.leaf)
  expect(reply?.role).toBe('assistant')
  expect(reply?.content).toContain('Hello there')

  // the old question, with its reply
  await versions.getByTitle('Previous version').click()
  await expect(page.locator('.msg-user').nth(1)).toHaveText('Another')
  await expect(lastReply(page)).toContainText('A wren.')
})

test('editing a message a later summary covers says the model is sent the summary', async ({
  page,
  app,
}) => {
  await seedLine(app)
  await page.goto(app)
  await openConversation(page, 'Line')
  // the first question: the summary on the first answer stands in for it
  const first = page.locator('.turn-user').first()
  await first.hover()
  await first.getByTitle('Edit the message').click()
  await expect(page.getByText('A later summary stands in for this message')).toBeVisible()
  await page.getByRole('button', { name: 'Cancel' }).click()

  // the second question comes after the summary: it is sent
  const second = page.locator('.turn-user').nth(1)
  await second.hover()
  await second.getByTitle('Edit the message').click()
  await expect(page.getByRole('textbox', { name: 'Edit the message' })).toBeVisible()
  await expect(page.getByText('A later summary stands in for this message')).toHaveCount(0)
})

test.describe('on a touchscreen', () => {
  test.use({ viewport: { width: 375, height: 812 }, hasTouch: true, isMobile: true })

  test("a question's actions always show, and its editor takes the column's width", async ({
    page,
    app,
  }) => {
    await seedLine(app)
    await page.goto(app)
    await page.getByTitle('Conversations').click()
    await page.locator('.navsession', { hasText: 'Line' }).click()
    const question = page.locator('.turn-user').nth(1)
    const edit = question.getByTitle('Edit the message')
    await expect(question.locator('.on-hover')).toHaveCSS('opacity', '1')
    await edit.click()
    const box = page.getByRole('textbox', { name: 'Edit the message' })
    await expect(box).toBeFocused()
    const thread = await page.locator('.thread').boundingBox()
    const editor = await page.locator('.msg-user--editing').boundingBox()
    // the column, less its padding
    expect(editor!.width).toBeGreaterThan(thread!.width - 40)
    const buttons = page.getByRole('button', { name: /^(Save and send|Save|Cancel)$/ })
    await expect(buttons).toHaveCount(3)
    for (const button of await buttons.all()) {
      const b = await button.boundingBox()
      expect(b!.x + b!.width).toBeLessThanOrEqual(375)
    }
  })
})
