// The message box's pickers: `:` and a shortcode lists emoji to put in its place; `/` and a
// shortcut lists the skills and + menu items to choose, as the + menu chooses them. Up, Down,
// Enter, Tab, Escape and a click work both lists.
import { questionsIn } from './chat'
import { expect, test } from './fixtures'
import { TEXT_MODEL, chooseModel, storeRequest } from './helpers'

const UPSCALE = {
  name: 'Upscale',
  description: 'when the user wants a picture larger',
  text: 'Upscale the picture 2x.',
  updated: 2,
}
const WRITING = {
  name: 'Technical writing',
  description: 'for documentation and how-to guides',
  text: 'Write short sentences.',
  updated: 1,
}

const messageBox = (page: import('@playwright/test').Page) =>
  page.getByPlaceholder('Write a message...')

test('typing : and a shortcode puts the emoji chosen in its place', async ({ page, app }) => {
  await page.goto(app)
  const box = messageBox(page)
  await box.pressSequentially('so good :sm')

  const picker = page.getByRole('listbox', { name: 'Emoji' })
  await expect(picker).toBeVisible()
  const rows = picker.getByRole('option')
  await expect(rows.nth(0)).toHaveText(/^😃\s*:smiley:$/)
  await expect(rows.nth(1)).toHaveText(/^😄\s*:smile:$/)
  await expect(rows.nth(0)).toHaveAttribute('aria-selected', 'true')
  // the list opens above the box
  const listBox = (await picker.boundingBox())!
  const textBox = (await box.boundingBox())!
  expect(listBox.y + listBox.height).toBeLessThanOrEqual(textBox.y + 1)

  // Down, then Enter: the second, in place of :sm, and nothing is sent
  await box.press('ArrowDown')
  await expect(rows.nth(1)).toHaveAttribute('aria-selected', 'true')
  await box.press('Enter')
  await expect(box).toHaveValue('so good 😄')
  await expect(picker).toBeHidden()
  await expect(questionsIn(page)).toHaveCount(0)

  // Tab chooses too
  await box.pressSequentially(' :tad')
  await box.press('Tab')
  await expect(box).toHaveValue('so good 😄 🎉')

  // a click chooses a row, and the caret stays in the box
  await box.pressSequentially(' :+')
  await picker.getByRole('option', { name: ':+1:' }).click()
  await expect(box).toHaveValue('so good 😄 🎉 👍')
  await expect(box).toBeFocused()
})

test('the emoji list opens only at a word of its own, and Escape closes it', async ({
  page,
  app,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  const box = messageBox(page)
  const picker = page.getByRole('listbox', { name: 'Emoji' })

  // inside a word: a time, an address, a smiley
  await box.pressSequentially('at 12:30 see http://example')
  await expect(picker).toBeHidden()
  await box.pressSequentially(' :D')
  await expect(picker).toBeHidden()

  await box.pressSequentially(' :hear')
  await expect(picker).toBeVisible()
  await box.press('Escape')
  await expect(picker).toBeHidden()
  // closed for this word: Enter sends
  await box.pressSequentially('t')
  await expect(picker).toBeHidden()
  await box.press('Enter')
  await expect(questionsIn(page).last()).toContainText(':heart')

  // a new word opens it again
  await box.pressSequentially(':hear')
  await expect(picker).toBeVisible()
  // a space ends the word, and the list
  await box.press('Space')
  await expect(picker).toBeHidden()
})

test('a skill is chosen by its shortcut, as the + menu chooses it', async ({ page, app }) => {
  await storeRequest(app, '/skills/upscale', 'PUT', UPSCALE)
  await storeRequest(app, '/skills/writing', 'PUT', WRITING)
  await storeRequest(app, '/aliases/upscale', 'PUT', { alias: 'us' })
  await page.goto(app)
  const box = messageBox(page)
  const picker = page.getByRole('listbox', { name: 'Skills and options' })

  await box.pressSequentially('/us')
  const rows = picker.getByRole('option')
  await expect(rows.nth(0)).toContainText('Upscale')
  await expect(rows.nth(0)).toContainText('/us')
  await expect(rows.nth(0)).toHaveAttribute('aria-selected', 'true')
  await box.press('Enter')
  // the shortcut goes; the skill is the next message's, as the chip under the box says
  await expect(box).toHaveValue('')
  await expect(page.locator('.hint .webchip', { hasText: 'Upscale' })).toBeVisible()

  // by a word of its name, and chosen again it is let go, as in the + menu
  await box.pressSequentially('/wri')
  await expect(rows).toHaveCount(1)
  await expect(rows.nth(0)).toContainText('Technical writing')
  await rows.nth(0).click()
  await expect(page.locator('.hint .webchip', { hasText: 'Technical writing' })).toBeVisible()
  await expect(page.locator('.hint .webchip', { hasText: 'Upscale' })).toHaveCount(0)
  await box.pressSequentially('/wri')
  await expect(rows.nth(0).locator('svg')).toHaveCount(2)
  await box.press('Tab')
  await expect(page.locator('.hint .webchip')).toHaveCount(0)

  // what is written around the shortcut stays
  await box.pressSequentially('make it /us')
  await box.press('Enter')
  await expect(box).toHaveValue('make it ')
  await expect(page.locator('.hint .webchip', { hasText: 'Upscale' })).toBeVisible()
})

test('/w turns web search on; /doc attaches a document', async ({ page, app }) => {
  await page.goto(app)
  const box = messageBox(page)
  const picker = page.getByRole('listbox', { name: 'Skills and options' })

  await box.pressSequentially('/w')
  await expect(picker.getByRole('option').nth(0)).toContainText('Web search')
  await expect(picker.getByRole('option').nth(0)).toContainText('/web')
  await box.press('Enter')
  await expect(box).toHaveValue('')
  await expect(page.locator('.hint .webchip', { hasText: 'Web search' })).toBeVisible()
  await expect
    .poll(async () => (await (await storeRequest(app, '/settings')).json()).web)
    .toBe(true)

  // an a/b path or a URL opens nothing
  await box.pressSequentially('see a/web or http://x/web')
  await expect(picker).toBeHidden()
  await box.fill('')

  const chooser = page.waitForEvent('filechooser')
  await box.pressSequentially('/doc')
  await box.press('Enter')
  await (
    await chooser
  ).setFiles({ name: 'notes.txt', mimeType: 'text/plain', buffer: Buffer.from('some notes') })
  await expect(page.locator('.cchip', { hasText: 'notes.txt' })).toBeVisible()
})

test('shortcuts are set in the skill library and Settings, none twice', async ({ page, app }) => {
  await storeRequest(app, '/skills/upscale', 'PUT', UPSCALE)
  await storeRequest(app, '/skills/writing', 'PUT', WRITING)
  await page.goto(app + '#skills')
  const editor = page.getByRole('region', { name: 'Skill editor' })
  const list = page.getByRole('region', { name: 'Skills' })

  await list.locator('.menu__item', { hasText: 'Upscale' }).click()
  await editor.getByLabel('Shortcut').fill('/Up')
  await editor.getByLabel('Shortcut').press('Tab')
  await expect(editor.getByLabel('Shortcut')).toHaveValue('up')
  await expect
    .poll(async () => (await (await storeRequest(app, '/aliases')).json()).upscale)
    .toBe('up')

  // taken by another skill, or by a + menu item: refused, saying whose it is
  await list.locator('.menu__item', { hasText: 'Technical writing' }).click()
  await expect(editor.getByLabel('Shortcut')).toHaveValue('')
  await editor.getByLabel('Shortcut').fill('up')
  await editor.getByLabel('Shortcut').press('Tab')
  await expect(editor.getByRole('alert')).toHaveText('/up is the shortcut of Upscale already.')
  await editor.getByLabel('Shortcut').fill('web')
  await editor.getByLabel('Shortcut').press('Tab')
  await expect(editor.getByRole('alert')).toHaveText('/web is the shortcut of Web search already.')
  await editor.getByLabel('Shortcut').fill('two words')
  await editor.getByLabel('Shortcut').press('Tab')
  await expect(editor.getByRole('alert')).toContainText('one word')
  expect((await (await storeRequest(app, '/aliases')).json()).writing).toBeUndefined()

  // the server refuses a clash too
  const clash = await fetch(app + '/store/aliases/writing', {
    method: 'PUT',
    headers: { 'X-Nektar-UI': '1', 'Content-Type': 'application/json' },
    body: JSON.stringify({ alias: 'UP' }),
  })
  expect(clash.status).toBe(409)

  // the + menu's in Settings: web search's changed, its old one free for a skill
  await page.goto(app + '#settings/general')
  const general = page.locator('#general')
  await expect(general.getByLabel('Web search')).toHaveValue('web')
  await general.getByLabel('Web search').fill('search')
  await general.getByLabel('Web search').press('Tab')
  await expect
    .poll(async () => (await (await storeRequest(app, '/aliases')).json())['menu:web'])
    .toBe('search')

  await page.goto(app)
  const box = messageBox(page)
  await box.pressSequentially('/sea')
  const rows = page.getByRole('listbox', { name: 'Skills and options' }).getByRole('option')
  await expect(rows.nth(0)).toContainText('Web search')
  await expect(rows.nth(0)).toContainText('/search')
  await box.fill('')
  await box.pressSequentially('/up')
  await expect(rows.nth(0)).toContainText('Upscale')
})
