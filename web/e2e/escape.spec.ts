// Escape stops the reply being written, unless it closes something first: with a menu open, or a
// question asked in place, the first Escape closes that and the reply goes on, and the next one
// stops the reply.
import type { Locator, Page } from '@playwright/test'
import { lastReply } from './chat'
import type { FakeFlm } from './fake-flm'
import { expect, test } from './fixtures'
import { TEXT_MODEL, chooseModel, openConversation, seedLine, send } from './helpers'

/** Asks for a reply that goes on being written while a test opens and closes something under it,
 * and never ends by itself, and waits for its first words. */
async function askSlowly(page: Page, flm: FakeFlm) {
  flm.hold()
  await send(page, 'a slow one')
  await expect(lastReply(page)).toContainText('xxx')
  flm.trickle()
}

/** The reply is still being written: it grows, nothing says it stopped, and it can be stopped. */
async function expectStillWriting(page: Page, flm: FakeFlm) {
  const written = async () => (await lastReply(page).innerText()).length
  const before = await written()
  await expect.poll(written).toBeGreaterThan(before)
  await expect(page.getByText('Stopped.')).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Stop' })).toBeVisible()
  expect(flm.disconnects).toBe(0)
}

async function expectStopped(page: Page, flm: FakeFlm) {
  await expect(page.getByText('Stopped.')).toBeVisible()
  await expect(page.getByRole('button', { name: 'Stop' })).toHaveCount(0)
  await expect.poll(() => flm.disconnects).toBe(1) // FLM saw the reply end
}

/** The menus of a chat that is being answered: the button that opens each, and something that
 * shows only while it is open. */
const MENUS: { menu: string; button: string | RegExp; shown: (page: Page) => Locator }[] = [
  {
    menu: 'the export menu',
    button: 'Export the conversation',
    shown: (page) => page.getByRole('button', { name: 'Markdown (.md)' }),
  },
  {
    menu: 'the + menu of the message box',
    button: 'Options',
    shown: (page) => page.getByRole('button', { name: 'Attach a document' }),
  },
  {
    menu: 'the menu of how replies show their work',
    button: 'How replies show their work',
    shown: (page) => page.getByRole('menu', { name: 'Show the work' }),
  },
  {
    menu: 'the model menu of the top bar',
    button: /^Model: /,
    shown: (page) => page.getByRole('link', { name: 'Manage models…' }),
  },
]

for (const { menu, button, shown } of MENUS) {
  test(`Escape with ${menu} open closes it, and only the next one stops the reply`, async ({
    page,
    app,
    flm,
  }) => {
    await chooseModel(app, TEXT_MODEL)
    await page.goto(app)
    await askSlowly(page, flm)

    await page.getByRole('button', { name: button }).click()
    await expect(shown(page)).toBeVisible()
    await page.keyboard.press('Escape')
    await expect(shown(page)).toBeHidden()
    await expectStillWriting(page, flm)

    await page.keyboard.press('Escape')
    await expectStopped(page, flm)
  })
}

test('Escape on the question of deleting a message takes it back, and the reply goes on', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await seedLine(app)
  await page.goto(app)
  await openConversation(page, 'Line')
  // asked of the newest reply, and left unanswered while the next question is sent
  await page.getByTitle('Delete this message').last().click()
  const question = page.getByRole('group', { name: 'Delete this message?' })
  await expect(question).toBeVisible()
  await askSlowly(page, flm)

  await question.getByRole('button', { name: 'Cancel' }).focus()
  await page.keyboard.press('Escape')
  await expect(question).toBeHidden()
  await expectStillWriting(page, flm)

  await page.keyboard.press('Escape')
  await expectStopped(page, flm)
})

test('Escape with nothing open stops the reply at once', async ({ page, app, flm }) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  await askSlowly(page, flm)
  await page.keyboard.press('Escape')
  await expectStopped(page, flm)
})

test('Escape closes the model menu of a new chat', async ({ page, app }) => {
  await page.goto(app)
  await page.getByRole('button', { name: 'Choose a model' }).click()
  const models = page.getByRole('link', { name: 'Manage models…' })
  await expect(models).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(models).toBeHidden()
})
