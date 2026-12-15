// The bin: Delete in a chat's ⋯ menu puts it there at once, out of the list, with Undo; from the
// bin, at the foot of the list, a chat is restored or deleted for good, and the bin emptied after
// it asks once.
import type { Locator, Page } from '@playwright/test'
import { expect, test } from './fixtures'
import { savedBin, savedConversations, seedConversations, storeRequest } from './helpers'

const list = (page: Page) => page.getByRole('complementary', { name: 'Conversations' })
const chatRow = (page: Page, title: string) => list(page).locator('.navsession', { hasText: title })
const binButton = (page: Page) => list(page).getByRole('button', { name: /^Bin/ })
const binDialog = (page: Page) => page.getByRole('dialog', { name: 'Bin' })
const inBin = (page: Page) => binDialog(page).getByRole('listitem')

/** Alpha and Beta loose, Gamma in the project Garden. */
async function seed(app: string) {
  await seedConversations(app, [
    { id: 'alpha', title: 'Alpha', created: 3, messages: [{ role: 'user', content: 'a' }] },
    { id: 'beta', title: 'Beta', created: 2, messages: [{ role: 'user', content: 'b' }] },
    { id: 'gamma', title: 'Gamma', created: 1, messages: [{ role: 'user', content: 'g' }] },
  ])
  await storeRequest(app, '/projects/garden', 'PUT', { name: 'Garden', parent: null })
  await storeRequest(app, '/conversations/gamma/project', 'PUT', { project: 'garden' })
}

async function openList(page: Page, app: string) {
  await page.goto(app)
  await page.getByTitle('Conversations').click()
  await expect(list(page)).toBeVisible()
}

/** Clicks a row's ⋯, which shows while the pointer is on the row: hovering again if the list
 * moved under it as it loaded. */
async function showActions(row: Locator, name: string) {
  await expect(async () => {
    await row.hover()
    await row.getByRole('button', { name }).click({ timeout: 1000 })
  }).toPass()
}

/** Deletes a listed chat from its ⋯ menu. */
async function deleteChat(page: Page, title: string) {
  await showActions(chatRow(page, title), 'More actions for ' + title)
  await page.getByRole('menuitem', { name: 'Delete' }).click()
}

const binnedTitles = async (app: string) => (await savedBin(app)).map((c) => c.title).toSorted()
const listedTitles = async (app: string) =>
  (await savedConversations(app)).map((c) => c.title).toSorted()

test('Delete in a chat’s menu puts it in the bin at once, and Undo brings it back', async ({
  page,
  app,
}) => {
  await seed(app)
  await openList(page, app)
  await expect(binButton(page)).not.toContainText(/\d/)

  await deleteChat(page, 'Alpha')
  // no question: the row goes, and the list says where, with Undo
  await expect(chatRow(page, 'Alpha')).toHaveCount(0)
  await expect(list(page).getByRole('group')).toHaveCount(0)
  const notice = list(page).getByRole('status')
  await expect(notice).toHaveText(/Moved to the bin/)
  await expect(binButton(page)).toContainText('1')
  await expect.poll(() => binnedTitles(app)).toEqual(['Alpha'])
  await expect.poll(() => listedTitles(app)).toEqual(['Beta', 'Gamma'])

  await notice.getByRole('button', { name: 'Undo' }).click()
  await expect(chatRow(page, 'Alpha')).toBeVisible()
  await expect(binButton(page)).not.toContainText(/\d/)
  await expect.poll(() => binnedTitles(app)).toEqual([])
  await expect.poll(() => listedTitles(app)).toEqual(['Alpha', 'Beta', 'Gamma'])
})

test('the bin restores a chat into its project, and deletes one for good', async ({
  page,
  app,
}) => {
  await seed(app)
  await storeRequest(app, '/settings', 'PUT', { binDays: 5 })
  await openList(page, app)
  // Gamma is in Garden, shown open
  await list(page).locator('.proj', { hasText: 'Garden' }).click()
  await deleteChat(page, 'Gamma')
  await deleteChat(page, 'Beta')
  await expect(binButton(page)).toContainText('2')

  await binButton(page).click()
  await expect(binDialog(page)).toBeVisible()
  await expect(binDialog(page)).toHaveAccessibleDescription(/Deleted chats wait here 5 days/)
  // the latest binned first, with where it came from and how long it has left
  await expect(inBin(page)).toHaveText([
    /Beta\s*Goes for good in 5 days/,
    /Gamma\s*From Garden · Goes for good in 5 days/,
  ])

  await binDialog(page).getByRole('button', { name: 'Restore Gamma' }).click()
  await expect(inBin(page)).toHaveCount(1)
  await expect.poll(() => binnedTitles(app)).toEqual(['Beta'])
  await expect
    .poll(async () => {
      const saved = (await savedConversations(app)) as { title: string; projectId?: string }[]
      return saved.find((c) => c.title === 'Gamma')?.projectId
    })
    .toBe('garden')

  await binDialog(page).getByRole('button', { name: 'Delete Beta for good' }).click()
  await expect(binDialog(page).getByText('The bin is empty.')).toBeVisible()
  await expect.poll(() => binnedTitles(app)).toEqual([])
  await expect.poll(() => listedTitles(app)).toEqual(['Alpha', 'Gamma'])

  await binDialog(page).getByRole('button', { name: 'Done' }).click()
  await expect(binDialog(page)).toBeHidden()
  await expect(list(page).locator('.proj__chats').getByText('Gamma')).toBeVisible()
})

test('emptying the bin asks once, as it can’t be undone', async ({ page, app }) => {
  await seed(app)
  await openList(page, app)
  await deleteChat(page, 'Alpha')
  await deleteChat(page, 'Beta')
  await binButton(page).click()
  await expect(inBin(page)).toHaveCount(2)

  // Cancel keeps them
  await binDialog(page).getByRole('button', { name: 'Empty bin…' }).click()
  await expect(binDialog(page).getByRole('alert')).toHaveText(
    'Delete 2 chats for good? This can’t be undone.',
  )
  await binDialog(page).getByRole('button', { name: 'Cancel' }).click()
  await expect(inBin(page)).toHaveCount(2)

  await binDialog(page).getByRole('button', { name: 'Empty bin…' }).click()
  await binDialog(page).getByRole('button', { name: 'Delete for good' }).click()
  await expect(binDialog(page).getByText('The bin is empty.')).toBeVisible()
  await expect(binDialog(page).getByRole('button', { name: 'Empty bin…' })).toBeDisabled()
  await expect.poll(() => binnedTitles(app)).toEqual([])
  await expect.poll(() => listedTitles(app)).toEqual(['Gamma'])
})

test('a chat in the bin keeps its draft until it is deleted for good', async ({ page, app }) => {
  await seed(app)
  await page.goto(app + '#chat/beta')
  const box = page.getByPlaceholder('Write a message...')
  await box.fill('Never sent')
  const draft = async () => {
    const response = await fetch(`${app}/store/drafts/beta`, { headers: { 'X-Nektar-UI': '1' } })
    return response.status === 404 ? null : ((await response.json()) as { text: string }).text
  }
  await expect.poll(draft).toBe('Never sent')

  await page.getByTitle('Conversations').click()
  await deleteChat(page, 'Beta')
  // the open chat went: a new one takes its place, without its text
  await expect(page).toHaveURL(/#chat$/)
  await expect(box).toHaveValue('')
  await expect.poll(() => binnedTitles(app)).toEqual(['Beta'])
  expect(await draft()).toBe('Never sent')

  await binButton(page).click()
  await binDialog(page).getByRole('button', { name: 'Delete Beta for good' }).click()
  await expect.poll(draft).toBeNull()
})
