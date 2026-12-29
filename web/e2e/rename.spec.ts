// A name edited where it stands (InlineEdit.svelte): Enter saves it, Escape doesn't, and leaving the
// field saves it in the sidebar and lets go of it in the top bar.
import type { Page } from '@playwright/test'
import { chatNamed, repliesIn } from './chat'
import { expect, test } from './fixtures'
import { openConversation, savedConversations, seedConversations, storeRequest } from './helpers'

const messages = [
  { role: 'user', content: 'Is it raining?' },
  { role: 'assistant', content: 'No.' },
]

async function open(page: Page, app: string) {
  await seedConversations(app, [{ id: 'rain', title: 'Rain', created: 1, messages }])
  await storeRequest(app, '/projects/loom', 'PUT', { name: 'Loom', parent: null })
  await page.goto(app)
  await openConversation(page, 'Rain')
}

const titles = async (app: string) => (await savedConversations(app)).map((c) => c.title)
const projects = async (app: string) =>
  ((await (await storeRequest(app, '/projects')).json()) as { name: string }[]).map((p) => p.name)

const list = (page: Page) => page.getByRole('complementary', { name: 'Conversations' })

/** Starts to rename the chat or project called `name` in the sidebar, from its menu. */
async function renameInList(page: Page, name: string) {
  const row = list(page).locator('.navsession, .proj', { hasText: name })
  await row.click({ button: 'right' })
  await page.getByRole('menuitem', { name: 'Rename' }).click()
}

test('leaving the field saves a chat’s and a project’s name in the sidebar', async ({
  page,
  app,
}) => {
  await open(page, app)
  await page.getByTitle('Conversations').click()
  const chat = page.getByRole('textbox', { name: 'Chat name' })
  await renameInList(page, 'Rain')
  await expect(chat).toBeFocused()
  // all of it is selected: typing replaces it
  await page.keyboard.type('Weather')
  await list(page).getByPlaceholder('Search conversations').click()
  await expect(chat).toHaveCount(0)
  await expect.poll(() => titles(app)).toEqual(['Weather'])

  await renameInList(page, 'Weather')
  await page.keyboard.type('Storm')
  await page.keyboard.press('Escape')
  await expect(chat).toHaveCount(0)
  await expect(list(page)).toContainText('Weather')

  await renameInList(page, 'Loom')
  await page.keyboard.type('Weave')
  await list(page).getByPlaceholder('Search conversations').click()
  await expect.poll(() => projects(app)).toEqual(['Weave'])
  expect(await titles(app)).toEqual(['Weather'])
})

test('a new project is made once, by Enter or by leaving its field', async ({ page, app }) => {
  await open(page, app)
  await page.getByTitle('Conversations').click()
  const add = page.getByRole('button', { name: 'New project', exact: true })
  const name = page.getByRole('textbox', { name: 'Project name' })
  await add.click()
  await expect(name).toBeFocused()
  await page.keyboard.type('Warp')
  await page.keyboard.press('Enter')
  await expect(name).toHaveCount(0)
  await add.click()
  await page.keyboard.type('Weft')
  await list(page).getByPlaceholder('Search conversations').click()
  await expect(name).toHaveCount(0)
  await add.click()
  await page.keyboard.type('Never')
  await page.keyboard.press('Escape')
  await expect(name).toHaveCount(0)
  await expect.poll(async () => (await projects(app)).toSorted()).toEqual(['Loom', 'Warp', 'Weft'])
})

test('in the top bar only Enter saves the name', async ({ page, app }) => {
  await open(page, app)
  const title = page.getByTitle('Rename the conversation')
  const field = page.getByRole('textbox', { name: 'Conversation title' })
  await title.click()
  await page.keyboard.type('Weather')
  await repliesIn(page).click()
  await expect(field).toHaveCount(0)
  await expect(title).toHaveText('Rain')

  await title.click()
  await page.keyboard.type('Storm')
  await page.keyboard.press('Escape')
  await expect(title).toHaveText('Rain')

  await title.click()
  await page.keyboard.type('Drizzle')
  await page.keyboard.press('Enter')
  await expect(title).toHaveText('Drizzle')
  await expect.poll(() => titles(app)).toEqual(['Drizzle'])
})

test('a name that comes from elsewhere meanwhile leaves what is typed alone', async ({
  page,
  app,
}) => {
  await seedConversations(app, [{ id: 'sun', title: 'Sun', created: 1, messages }])
  await open(page, app)
  await page.getByTitle('Conversations').click()
  await renameInList(page, 'Rain')
  await page.keyboard.type('Mine')

  // both renamed on another device, which this page finds out as it is looked at again
  const change = { created: 1, updated: 5, promptId: null, leaf: 'm1' }
  await storeRequest(app, '/conversations/rain', 'PUT', { ...change, title: 'Elsewhere' })
  await storeRequest(app, '/conversations/sun', 'PUT', { ...change, title: 'Moon' })
  await page.evaluate(() => window.dispatchEvent(new Event('focus')))
  await expect(chatNamed(list(page), 'Moon')).toBeVisible()
  const field = page.getByRole('textbox', { name: 'Chat name' })
  await expect(field).toHaveValue('Mine')
  await field.press('Enter')
  await expect.poll(async () => (await titles(app)).toSorted()).toEqual(['Mine', 'Moon'])
})
