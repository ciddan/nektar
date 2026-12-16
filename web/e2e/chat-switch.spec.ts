// Switching chats from the keyboard: Ctrl+Tab's switcher of the chats last viewed, as an editor's
// tab switcher, and the quick-open box from Ctrl+Shift+P or Ctrl+K, to go to a chat by typing.
// Which chats were viewed is kept with the settings, so the order survives a reload.
import type { Page } from '@playwright/test'
import { expect, test } from './fixtures'
import { seedConversations, storeRequest } from './helpers'

/** Alpha and Beta loose, Gamma in the project Garden, each with a message of its own. */
async function seed(app: string) {
  await seedConversations(app, [
    {
      id: 'alpha',
      title: 'Alpha',
      created: 3,
      messages: [{ role: 'user', content: 'From Alpha' }],
    },
    { id: 'beta', title: 'Beta', created: 2, messages: [{ role: 'user', content: 'From Beta' }] },
    {
      id: 'gamma',
      title: 'Gamma',
      created: 1,
      messages: [{ role: 'user', content: 'From Gamma' }],
    },
  ])
  await storeRequest(app, '/projects/garden', 'PUT', { name: 'Garden', parent: null })
  await storeRequest(app, '/conversations/gamma/project', 'PUT', { project: 'garden' })
}

/** The chat the page shows is `title`'s. */
async function showing(page: Page, title: string) {
  await expect(page).toHaveURL(new RegExp(`#chat/${title.toLowerCase()}$`))
  await expect(page.getByText(`From ${title}`)).toBeVisible()
}

/** Views Alpha, then Beta, then Gamma, as by following their addresses. */
async function viewInTurn(page: Page, app: string) {
  await page.goto(`${app}/#chat/alpha`)
  await showing(page, 'Alpha')
  for (const title of ['Beta', 'Gamma']) {
    await page.evaluate((id) => (location.hash = `#chat/${id}`), title.toLowerCase())
    await showing(page, title)
  }
}

const recentSaved = async (app: string) =>
  (await (await storeRequest(app, '/settings')).json()).recentChats as string[] | undefined

const switcher = (page: Page) => page.getByRole('dialog', { name: 'Recent chats' })
const quickOpen = (page: Page) => page.getByRole('dialog', { name: 'Go to a chat' })
const highlighted = (dialog: ReturnType<typeof switcher>) =>
  dialog.getByRole('option', { selected: true })

/** Presses `key` (Tab, or the key above it) `times` times with Ctrl held, and lets go. */
async function ctrlTab(page: Page, times = 1, key = 'Tab') {
  await page.keyboard.down('Control')
  for (let i = 0; i < times; i++) await page.keyboard.press(key)
  await page.keyboard.up('Control')
}

test('a quick Ctrl+Tab goes back to the chat viewed before, and again flips back', async ({
  page,
  app,
}) => {
  await seed(app)
  await viewInTurn(page, app)
  // the order viewed, not the list's (Alpha is the newest there)
  await expect.poll(() => recentSaved(app)).toEqual(['gamma', 'beta', 'alpha'])

  await ctrlTab(page)
  await showing(page, 'Beta')
  await expect(switcher(page)).toBeHidden()
  await ctrlTab(page)
  await showing(page, 'Gamma')
  await expect.poll(() => recentSaved(app)).toEqual(['gamma', 'beta', 'alpha'])
})

test('holding Ctrl, each Tab moves down the recent chats, and letting go opens one', async ({
  page,
  app,
}) => {
  await seed(app)
  await viewInTurn(page, app)

  await page.keyboard.down('Control')
  await page.keyboard.press('Tab')
  const dialog = switcher(page)
  await expect(dialog.getByRole('option')).toHaveText([/Gamma.*this chat.*Garden/, /Beta/, /Alpha/])
  await expect(highlighted(dialog)).toHaveText(/Beta/)
  await page.keyboard.press('Tab')
  await expect(highlighted(dialog)).toHaveText(/Alpha/)
  // round to the top, and back up with Shift
  await page.keyboard.press('Tab')
  await expect(highlighted(dialog)).toHaveText(/Gamma/)
  await page.keyboard.press('Shift+Tab')
  await expect(highlighted(dialog)).toHaveText(/Alpha/)
  await page.keyboard.up('Control')

  await expect(dialog).toBeHidden()
  await showing(page, 'Alpha')
  await expect.poll(() => recentSaved(app)).toEqual(['alpha', 'gamma', 'beta'])
})

test('Escape closes the switcher and stays; the key above Tab works as Tab does', async ({
  page,
  app,
}) => {
  await seed(app)
  await viewInTurn(page, app)

  await page.keyboard.down('Control')
  await page.keyboard.press('Tab')
  await expect(switcher(page)).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(switcher(page)).toBeHidden()
  await page.keyboard.up('Control')
  await showing(page, 'Gamma')

  // browsers keep Ctrl+Tab for their tabs: Ctrl and the key above Tab is there everywhere
  await ctrlTab(page, 2, 'Backquote')
  await showing(page, 'Alpha')
})

test('a click on a recent chat opens it', async ({ page, app }) => {
  await seed(app)
  await viewInTurn(page, app)

  await page.keyboard.down('Control')
  await page.keyboard.press('Tab')
  await switcher(page).getByRole('option', { name: /Alpha/ }).click()
  await page.keyboard.up('Control')
  await showing(page, 'Alpha')
})

test('the order survives a reload, and binned chats leave it', async ({ page, app }) => {
  await seed(app)
  await viewInTurn(page, app)
  await expect.poll(() => recentSaved(app)).toEqual(['gamma', 'beta', 'alpha'])

  await page.reload()
  await showing(page, 'Gamma')
  await ctrlTab(page)
  await showing(page, 'Beta')

  // Delete in Alpha's menu puts it in the bin: it leaves the recent chats at once
  await page.getByTitle('Conversations').click()
  const row = page.locator('.navsession', { hasText: 'Alpha' })
  await expect(async () => {
    await row.hover()
    await row.getByRole('button', { name: 'More actions for Alpha' }).click({ timeout: 1000 })
  }).toPass()
  await page.getByRole('menuitem', { name: 'Delete' }).click()
  await expect.poll(() => recentSaved(app)).toEqual(['beta', 'gamma'])

  // one binned elsewhere is no longer listed, so it isn't offered either
  await storeRequest(app, '/conversations/gamma/bin', 'POST')
  await page.reload()
  await showing(page, 'Beta')
  await page.keyboard.down('Control')
  await page.keyboard.press('Tab')
  await page.keyboard.up('Control')
  await expect(switcher(page)).toBeHidden()
  await showing(page, 'Beta')
})

test('Ctrl+Shift+P lists the recent chats, and typing finds one by title or project', async ({
  page,
  app,
}) => {
  await seed(app)
  await viewInTurn(page, app)

  await page.keyboard.press('Control+Shift+P')
  const box = quickOpen(page)
  const input = box.getByRole('combobox', { name: 'Go to a chat' })
  await expect(input).toBeFocused()
  await expect(box.getByRole('option')).toHaveText([/Gamma/, /Beta/, /Alpha/])
  // the chat viewed before this one: Enter goes back to it, as a tap of Ctrl+Tab does
  await expect(highlighted(box)).toHaveText(/Beta/)

  // by the project's name
  await input.fill('gard')
  await expect(box.getByRole('option')).toHaveText([/Gamma.*Garden/, /Search messages for “gard”/])
  await expect(box.locator('mark')).toHaveText(['Gard'])

  // by title, a word starting with it first, then the most recently viewed; the arrows move
  // the highlight
  await input.fill('a')
  await expect(box.getByRole('option')).toHaveText([/Alpha/, /Gamma/, /Beta/, /Search messages/])
  await expect(highlighted(box)).toHaveText(/Alpha/)
  await page.keyboard.press('ArrowDown')
  // Tab moves it too, and the focus stays in the box
  await page.keyboard.press('Tab')
  await expect(input).toBeFocused()
  await expect(highlighted(box)).toHaveText(/Beta/)
  await page.keyboard.press('Enter')
  await expect(box).toBeHidden()
  await showing(page, 'Beta')
  // ready to write in it
  await expect(page.locator('.composer textarea')).toBeFocused()
})

test('Escape closes the box and stays; Ctrl+K and the sidebar’s hint open it too', async ({
  page,
  app,
}) => {
  await seed(app)
  await viewInTurn(page, app)

  await page.keyboard.press('Control+K')
  await expect(quickOpen(page)).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(quickOpen(page)).toBeHidden()
  await showing(page, 'Gamma')

  await page.getByTitle('Conversations').click()
  await page.getByRole('button', { name: 'Go to a chat by its title' }).click()
  await expect(quickOpen(page)).toBeVisible()
  await quickOpen(page).getByRole('option', { name: /Alpha/ }).click()
  await showing(page, 'Alpha')
})

test('the box hands words it finds in no title to the sidebar’s search', async ({ page, app }) => {
  await seed(app)
  await viewInTurn(page, app)

  await page.keyboard.press('Control+Shift+P')
  const box = quickOpen(page)
  await box.getByRole('combobox').fill('From Beta')
  await expect(box.getByText('No chat’s title or project has “From Beta”.')).toBeVisible()
  await page.keyboard.press('Enter')

  await expect(box).toBeHidden()
  const search = page.getByPlaceholder('Search conversations')
  await expect(search).toHaveValue('From Beta')
  await expect(search).toBeFocused()
  await expect(page.locator('.navsession')).toHaveText([/Beta/])
})

test('while the sidebar shows a search, the switcher still offers every recent chat', async ({
  page,
  app,
}) => {
  await seed(app)
  await viewInTurn(page, app)
  await page.getByTitle('Conversations').click()
  await page.getByPlaceholder('Search conversations').fill('Alpha')
  await expect(page.locator('.navsession')).toHaveText([/Alpha/])

  await page.locator('.composer textarea').focus()
  await ctrlTab(page)
  await showing(page, 'Beta')
})

test('the number of recent chats kept is a setting, within its bounds', async ({ page, app }) => {
  await page.goto(`${app}/#settings/general`)
  const field = page.getByLabel(/Recent chats to switch between/)
  await expect(field).toHaveValue('20')
  await field.fill('2')
  await field.press('Enter')
  await field.blur()
  await expect(field).toHaveValue('5')
  await expect
    .poll(async () => (await (await storeRequest(app, '/settings')).json()).recentKept)
    .toBe(5)
})

test.describe('on a phone', () => {
  test.use({ viewport: { width: 390, height: 800 } })

  test('neither the switcher nor the box opens', async ({ page, app }) => {
    await seed(app)
    await viewInTurn(page, app)
    await ctrlTab(page)
    await page.keyboard.press('Control+K')
    await expect(switcher(page)).toBeHidden()
    await expect(quickOpen(page)).toBeHidden()
    await showing(page, 'Gamma')
  })
})
