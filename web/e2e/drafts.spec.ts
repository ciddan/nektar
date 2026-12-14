// A draft per chat, kept by the server until it is sent (plans/drafts.md).
import type { Locator, Page } from '@playwright/test'
import { expect, test } from './fixtures'
import {
  TEXT_MODEL,
  VISION_MODEL,
  chooseModel,
  lastReply,
  openConversation,
  png,
  savedConversations,
  seedConversations,
  send,
} from './helpers'

const imagePicker = "input[type=file][accept='image/*']"
const box = (page: Page) => page.getByPlaceholder('Write a message...')

/** The draft the server keeps under `id`, or null. */
async function savedDraft(app: string, id: string) {
  const response = await fetch(`${app}/store/drafts/${id}`, { headers: { 'X-Nektar-UI': '1' } })
  if (response.status === 404) return null
  return (await response.json()) as { text: string; images: { name: string }[] }
}

const seedTwo = (app: string) =>
  seedConversations(app, [
    { id: 'alpha', title: 'Alpha', created: 1, messages: [{ role: 'user', content: 'a' }] },
    { id: 'beta', title: 'Beta', created: 2, messages: [{ role: 'user', content: 'b' }] },
  ])

/** The sidebar's entry for the chat `title`, with the sidebar open. */
/** The chat called `title` in the drawer, opened and still. */
async function listed(page: Page, title: string) {
  await page.getByTitle('Conversations').click()
  // the drawer slides in, and the page makes room for it
  await page.evaluate(() =>
    Promise.all(
      document
        .getAnimations()
        .filter((a) => a.effect?.getComputedTiming().endTime !== Infinity)
        .map((a) => a.finished),
    ),
  )
  return page.locator('.navsession', { hasText: title })
}

test('each chat keeps its own draft, through a reload and on another page', async ({
  page,
  context,
  app,
}) => {
  await chooseModel(app, VISION_MODEL)
  await seedTwo(app)
  await page.goto(app)

  await openConversation(page, 'Alpha')
  await box(page).fill('For alpha')
  await page.locator(imagePicker).setInputFiles({
    name: 'dot.png',
    mimeType: 'image/png',
    buffer: png(),
  })
  await expect(page.locator('.cchip', { hasText: 'dot.png' })).toBeVisible()
  await openConversation(page, 'Beta')
  await expect(box(page)).toHaveValue('')
  await expect(page.locator('.cchip')).toHaveCount(0)
  await box(page).fill('For beta')

  await openConversation(page, 'Alpha')
  await expect(box(page)).toHaveValue('For alpha')
  await expect(page.locator('.cchip', { hasText: 'dot.png' })).toBeVisible()
  await expect.poll(async () => (await savedDraft(app, 'beta'))?.text).toBe('For beta')
  await expect
    .poll(async () => (await savedDraft(app, 'alpha'))?.images)
    .toEqual([expect.objectContaining({ name: 'dot.png' })])

  await page.reload()
  await openConversation(page, 'Beta')
  await expect(box(page)).toHaveValue('For beta')
  await openConversation(page, 'Alpha')
  await expect(box(page)).toHaveValue('For alpha')
  await expect(page.locator('.cchip img')).toBeVisible()

  const other = await context.newPage()
  await other.goto(app)
  await expect(await listed(other, 'Alpha')).toContainText('Draft')
  await expect(other.locator('.navsession', { hasText: 'Beta' })).toContainText('Draft')
  await other.locator('.navsession', { hasText: 'Alpha' }).click()
  await other.getByTitle('Conversations').click()
  await expect(box(other)).toHaveValue('For alpha')
})

test('the new chat keeps its draft, and sending it deletes it', async ({ page, app }) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  await box(page).fill('Half a question')
  await expect.poll(async () => (await savedDraft(app, 'new'))?.text).toBe('Half a question')
  await page.reload()
  await expect(box(page)).toHaveValue('Half a question')

  await box(page).press('Enter')
  await expect(lastReply(page)).toBeVisible()
  await expect(box(page)).toHaveValue('')
  await expect.poll(() => savedDraft(app, 'new')).toBeNull()
  await page.reload()
  await expect(box(page)).toHaveValue('')
})

test('the Draft tag shows as the user writes, and goes when the message is sent', async ({
  page,
  app,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await seedTwo(app)
  await page.goto(app)
  await openConversation(page, 'Alpha')
  await expect(await listed(page, 'Alpha')).not.toContainText('Draft')
  await page.getByTitle('Conversations').click()

  await box(page).fill('Next question')
  await expect(await listed(page, 'Alpha')).toContainText('Draft')
  await page.getByTitle('Conversations').click()

  await send(page, 'Next question')
  await expect(lastReply(page)).toBeVisible()
  await expect(await listed(page, 'Alpha')).not.toContainText('Draft')
  await expect.poll(() => savedDraft(app, 'alpha')).toBeNull()
})

test('deleting a chat asks first: Cancel and Escape keep it', async ({ page, app }) => {
  await chooseModel(app, TEXT_MODEL)
  await seedTwo(app)
  await page.goto(app)
  const alpha = await listed(page, 'Alpha')
  const asking = page.getByRole('group', { name: 'Delete Alpha?' })

  await askToDelete(page, alpha)
  await expect(asking).toContainText('Delete this chat?')
  // Cancel has the focus: Enter on a misclick keeps the chat
  await expect(asking.getByRole('button', { name: 'Cancel' })).toBeFocused()
  await page.keyboard.press('Enter')
  await expect(asking).toHaveCount(0)
  await expect(alpha).toBeVisible()

  await askToDelete(page, alpha)
  await page.keyboard.press('Escape')
  await expect(asking).toHaveCount(0)
  await expect(alpha).toBeVisible()
  expect((await savedConversations(app)).map((c) => c.title).toSorted()).toEqual(['Alpha', 'Beta'])

  await askToDelete(page, alpha)
  await asking.getByRole('button', { name: 'Delete' }).click()
  await expect(alpha).toHaveCount(0)
  await expect
    .poll(async () => (await savedConversations(app)).map((c) => c.title))
    .toEqual(['Beta'])
})

test('deleting a chat deletes its draft', async ({ page, app }) => {
  await chooseModel(app, TEXT_MODEL)
  await seedTwo(app)
  await page.goto(app)
  await openConversation(page, 'Beta')
  await box(page).fill('Never sent')
  await expect.poll(async () => (await savedDraft(app, 'beta'))?.text).toBe('Never sent')

  const beta = await listed(page, 'Beta')
  await askToDelete(page, beta)
  await page
    .getByRole('group', { name: 'Delete Beta?' })
    .getByRole('button', { name: 'Delete' })
    .click()
  await expect(page.locator('.navsession', { hasText: 'Beta' })).toHaveCount(0)
  await expect.poll(() => savedDraft(app, 'beta')).toBeNull()
  // the new chat it left for doesn't take its text
  await expect(box(page)).toHaveValue('')
})

/** asks to delete a listed chat, from its ⋯ menu */
async function askToDelete(page: Page, row: Locator) {
  await row.hover()
  await row.getByRole('button', { name: /^More actions for/ }).click()
  await page.getByRole('menuitem', { name: 'Delete' }).click()
}
