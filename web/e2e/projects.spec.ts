// Projects in the chat list: folders a chat goes into by its ⋯ menu or by dragging, that keep
// the order they're dragged into, and that take their chats with them when deleted.
import type { Locator, Page } from '@playwright/test'
import { expect, test } from './fixtures'
import {
  TEXT_MODEL,
  chooseModel,
  lastReply,
  savedConversations,
  seedConversations,
  send,
  storeRequest,
} from './helpers'

interface SavedProject {
  id: string
  name: string
  count: number
}

const savedProjects = async (app: string) =>
  (await (await storeRequest(app, '/projects')).json()) as SavedProject[]

/** Each saved chat's project, by title. */
async function projectsOfChats(app: string) {
  const saved = (await savedConversations(app)) as { title: string; projectId?: string | null }[]
  return Object.fromEntries(saved.map((c) => [c.title, c.projectId ?? null]))
}

const makeProject = (app: string, id: string, name: string) =>
  storeRequest(app, '/projects/' + id, 'PUT', { name })

const putInProject = (app: string, chat: string, project: string | null) =>
  storeRequest(app, `/conversations/${chat}/project`, 'PUT', { project })

/** Three chats, Alpha and Beta loose and Gamma in the project Garden. */
async function seed(app: string) {
  await seedConversations(app, [
    { id: 'alpha', title: 'Alpha', created: 3, messages: [{ role: 'user', content: 'a' }] },
    { id: 'beta', title: 'Beta', created: 2, messages: [{ role: 'user', content: 'b' }] },
    { id: 'gamma', title: 'Gamma', created: 1, messages: [{ role: 'user', content: 'g' }] },
  ])
  await makeProject(app, 'garden', 'Garden')
  await putInProject(app, 'gamma', 'garden')
}

const list = (page: Page) => page.getByRole('complementary', { name: 'Conversations' })
const chatRow = (page: Page, title: string) => list(page).locator('.navsession', { hasText: title })
const projectRow = (page: Page, name: string) => list(page).locator('.proj', { hasText: name })
/** the chats shown in a project, when it's open */
const chatsIn = (page: Page, name: string) =>
  projectRow(page, name)
    .locator('xpath=following-sibling::*[1][contains(@class, "proj__chats")]')
    .locator('.navsession')
const looseChats = (page: Page) => list(page).locator('.navloose .navsession')

/** The titles of the chats in a part of the list, sorted, but for the open chat that has nothing
 * in it yet. Chats sort by when they were last saved, which seeding makes much the same. */
const titles = (rows: Locator) =>
  rows.evaluateAll((all) =>
    all
      .map((row) => row.querySelector('span')?.textContent?.trim() ?? '')
      .filter((title) => title !== 'New chat')
      .toSorted(),
  )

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

async function chatMenu(page: Page, title: string) {
  const row = chatRow(page, title)
  await showActions(row, 'More actions for ' + title)
}

async function projectMenu(page: Page, name: string) {
  await showActions(projectRow(page, name), 'Actions for ' + name)
}

/** Drags with the mouse from one place on the page to another, in steps, as a hand does. */
async function drag(page: Page, from: Locator, to: Locator, where: 'middle' | 'top' = 'middle') {
  const a = (await from.boundingBox())!
  const b = (await to.boundingBox())!
  await page.mouse.move(a.x + 30, a.y + a.height / 2)
  await page.mouse.down()
  await page.mouse.move(a.x + 34, a.y + a.height / 2 + 8, { steps: 4 })
  const y = where === 'top' ? b.y + 3 : b.y + b.height / 2
  await page.mouse.move(b.x + 40, y, { steps: 12 })
  await page.mouse.up()
}

test('a new project is named, renamed, and an empty one goes without a dialog', async ({
  page,
  app,
}) => {
  await seed(app)
  await openList(page, app)

  await list(page).getByRole('button', { name: 'New project' }).click()
  const name = list(page).getByRole('textbox', { name: 'Project name' })
  await name.fill('  Recipes  ')
  await name.press('Enter')
  // a new project comes first, open, and empty
  await expect(list(page).locator('.proj')).toHaveText([/Recipes\s*0/, /Garden\s*1/])
  await expect(list(page).getByText('No chats yet.')).toBeVisible()
  await expect
    .poll(async () => (await savedProjects(app)).map((p) => p.name))
    .toEqual(['Recipes', 'Garden'])

  // Escape leaves the name as it was; Enter renames
  await projectMenu(page, 'Recipes')
  await page.getByRole('menuitem', { name: 'Rename' }).click()
  const rename = list(page).getByRole('textbox', { name: 'New name for Recipes' })
  await rename.fill('Never mind')
  await rename.press('Escape')
  await expect(projectRow(page, 'Recipes')).toBeVisible()
  await projectMenu(page, 'Recipes')
  await page.getByRole('menuitem', { name: 'Rename' }).click()
  await rename.fill('Baking')
  await rename.press('Enter')
  await expect(projectRow(page, 'Baking')).toBeVisible()
  await expect
    .poll(async () => (await savedProjects(app)).map((p) => p.name))
    .toEqual(['Baking', 'Garden'])

  // with no chats in it, deleting asks in the row
  await projectMenu(page, 'Baking')
  await page.getByRole('menuitem', { name: /^Delete project/ }).click()
  const asking = list(page).getByRole('group', { name: 'Delete Baking?' })
  await expect(asking.getByRole('button', { name: 'Cancel' })).toBeFocused()
  await asking.getByRole('button', { name: 'Delete' }).click()
  await expect(projectRow(page, 'Baking')).toHaveCount(0)
  await expect.poll(async () => (await savedProjects(app)).map((p) => p.name)).toEqual(['Garden'])
})

test('a chat moves into a project and out again by its menu, and Undo takes it back', async ({
  page,
  app,
}) => {
  await seed(app)
  await makeProject(app, 'recipes', 'Recipes')
  await openList(page, app)
  await expect.poll(() => titles(looseChats(page))).toEqual(['Alpha', 'Beta'])

  await chatMenu(page, 'Alpha')
  await page.getByRole('menuitem', { name: 'Move to project' }).click()
  await page.getByRole('menuitem', { name: /^Garden/ }).click()
  // the project opens to show it, and the list says where it went
  await expect.poll(() => titles(chatsIn(page, 'Garden'))).toEqual(['Alpha', 'Gamma'])
  await expect.poll(() => titles(looseChats(page))).toEqual(['Beta'])
  await expect(list(page).getByRole('status')).toContainText('Moved to Garden')
  await expect.poll(async () => (await projectsOfChats(app)).Alpha).toBe('garden')

  // its own project is ticked and can't be chosen again
  await chatMenu(page, 'Alpha')
  await page.getByRole('menuitem', { name: 'Move to project' }).click()
  await expect(page.getByRole('menuitem', { name: /^Garden/ })).toBeDisabled()
  await page.getByRole('menuitem', { name: 'Take out of project' }).click()
  await expect.poll(() => titles(looseChats(page))).toEqual(['Alpha', 'Beta'])
  await expect.poll(async () => (await projectsOfChats(app)).Alpha).toBeNull()

  // Undo puts it back where it was
  await list(page).getByRole('button', { name: 'Undo' }).click()
  await expect.poll(() => titles(chatsIn(page, 'Garden'))).toEqual(['Alpha', 'Gamma'])
  await expect.poll(async () => (await projectsOfChats(app)).Alpha).toBe('garden')

  // New project… from the menu names one and puts the chat in it
  await chatMenu(page, 'Beta')
  await page.getByRole('menuitem', { name: 'Move to project' }).click()
  await page.getByRole('menuitem', { name: 'New project…' }).click()
  const name = list(page).getByRole('textbox', { name: 'Project name' })
  await name.fill('Letters')
  await name.press('Enter')
  await expect.poll(() => titles(chatsIn(page, 'Letters'))).toEqual(['Beta'])
  await expect.poll(() => titles(looseChats(page))).toEqual([])
  await expect
    .poll(async () => {
      const letters = (await savedProjects(app)).find((p) => p.name === 'Letters')
      return letters && (await projectsOfChats(app)).Beta === letters.id
    })
    .toBe(true)
})

test('dragging moves a chat in and out of a project, and puts projects in order', async ({
  page,
  app,
}) => {
  await seed(app)
  await makeProject(app, 'recipes', 'Recipes')
  await openList(page, app)
  // Recipes came last, so it's first
  await expect(list(page).locator('.proj')).toHaveText([/Recipes/, /Garden/])

  await drag(page, chatRow(page, 'Alpha'), projectRow(page, 'Garden'))
  await expect.poll(() => titles(chatsIn(page, 'Garden'))).toEqual(['Alpha', 'Gamma'])
  await expect.poll(async () => (await projectsOfChats(app)).Alpha).toBe('garden')

  // onto the loose chats takes it out
  await drag(page, chatRow(page, 'Gamma'), looseChats(page).first())
  await expect.poll(() => titles(looseChats(page))).toEqual(['Beta', 'Gamma'])
  await expect.poll(async () => (await projectsOfChats(app)).Gamma).toBeNull()

  // a project dragged above another goes before it, and stays there
  await drag(page, projectRow(page, 'Garden'), projectRow(page, 'Recipes'), 'top')
  await expect(list(page).locator('.proj')).toHaveText([/Garden/, /Recipes/])
  await expect
    .poll(async () => (await savedProjects(app)).map((p) => p.id))
    .toEqual(['garden', 'recipes'])

  // Escape during a drag leaves everything where it was
  const beta = (await chatRow(page, 'Beta').boundingBox())!
  const garden = (await projectRow(page, 'Garden').boundingBox())!
  await page.mouse.move(beta.x + 30, beta.y + beta.height / 2)
  await page.mouse.down()
  await page.mouse.move(garden.x + 40, garden.y + garden.height / 2, { steps: 12 })
  await page.keyboard.press('Escape')
  await page.mouse.up()
  await expect.poll(() => titles(looseChats(page))).toEqual(['Beta', 'Gamma'])
})

test('folded projects stay folded after a reload', async ({ page, app }) => {
  await seed(app)
  await openList(page, app)
  await expect(chatsIn(page, 'Garden')).toHaveCount(0)
  await projectRow(page, 'Garden').click()
  await expect.poll(() => titles(chatsIn(page, 'Garden'))).toEqual(['Gamma'])
  await expect(projectRow(page, 'Garden')).toHaveAttribute('aria-expanded', 'true')

  await openList(page, app)
  await expect.poll(() => titles(chatsIn(page, 'Garden'))).toEqual(['Gamma'])
  await projectRow(page, 'Garden').click()
  await expect(chatsIn(page, 'Garden')).toHaveCount(0)
  await openList(page, app)
  await expect(projectRow(page, 'Garden')).toHaveAttribute('aria-expanded', 'false')
})

test("a project's + starts a chat in it, the main New chat outside any", async ({ page, app }) => {
  await chooseModel(app, TEXT_MODEL)
  await seed(app)
  await openList(page, app)

  const garden = projectRow(page, 'Garden')
  await garden.hover()
  await garden.getByRole('button', { name: 'New chat in Garden' }).click()
  await send(page, 'Which roses climb?')
  await expect(lastReply(page)).toBeVisible()
  await expect(page.locator('header').getByTitle('In the project Garden')).toBeVisible()
  await expect.poll(async () => (await projectsOfChats(app))['Which roses climb?']).toBe('garden')

  await list(page).getByRole('button', { name: 'New chat', exact: true }).click()
  await send(page, 'Something else')
  await expect(lastReply(page)).toHaveCount(1)
  await expect(page.locator('header').getByTitle(/^In the project/)).toHaveCount(0)
  await expect.poll(async () => (await projectsOfChats(app))['Something else']).toBeNull()
})

test('a fork stays in its project', async ({ page, app }) => {
  await chooseModel(app, TEXT_MODEL)
  await seedConversations(app, [
    {
      id: 'roses',
      title: 'Roses',
      created: 1,
      messages: [
        { role: 'user', content: 'Which roses climb?' },
        { role: 'assistant', content: 'Rambling roses.' },
      ],
    },
  ])
  await makeProject(app, 'garden', 'Garden')
  await putInProject(app, 'roses', 'garden')
  await page.goto(app + '#chat/roses')
  await lastReply(page).getByTitle('Fork the conversation').click()
  const dialog = page.getByRole('dialog', { name: 'Fork the conversation' })
  await dialog.getByRole('button', { name: 'Fork' }).click()
  await expect(dialog).toHaveCount(0)
  await expect
    .poll(async () => Object.values(await projectsOfChats(app)))
    .toEqual(['garden', 'garden'])
})

test('a search shows every match in one list, in projects or not', async ({ page, app }) => {
  await seedConversations(app, [
    { id: 'a', title: 'Roses outside', created: 2, messages: [{ role: 'user', content: 'x' }] },
    { id: 'b', title: 'Roses inside', created: 1, messages: [{ role: 'user', content: 'y' }] },
  ])
  await makeProject(app, 'garden', 'Garden')
  await putInProject(app, 'b', 'garden')
  await openList(page, app)
  await expect.poll(() => titles(looseChats(page))).toEqual(['Roses outside'])

  await list(page).getByPlaceholder('Search conversations').fill('roses')
  await expect(list(page).locator('.proj')).toHaveCount(0)
  await expect.poll(() => titles(looseChats(page))).toEqual(['Roses inside', 'Roses outside'])
  await list(page).getByPlaceholder('Search conversations').fill('')
  await expect(projectRow(page, 'Garden')).toBeVisible()
})

test('deleting a project asks with a tick box, then deletes its chats', async ({ page, app }) => {
  await seed(app)
  await putInProject(app, 'beta', 'garden')
  await page.goto(app + '#chat/gamma')
  await page.getByTitle('Conversations').click()

  await projectMenu(page, 'Garden')
  await page.getByRole('menuitem', { name: /^Delete project/ }).click()
  const dialog = page.getByRole('dialog', { name: 'Delete “Garden” and its 2 chats?' })
  await expect(dialog).toBeVisible()
  await expect(dialog.getByRole('listitem')).toHaveCount(2)
  await expect(dialog.getByRole('listitem').filter({ hasText: 'Beta' })).toBeVisible()
  await expect(dialog.getByRole('listitem').filter({ hasText: 'Gamma' })).toBeVisible()
  const confirm = dialog.getByRole('button', { name: 'Delete project and 2 chats' })
  await expect(confirm).toBeDisabled()
  await expect(dialog.getByRole('button', { name: 'Cancel' })).toBeFocused()

  // Cancel keeps it all
  await dialog.getByRole('button', { name: 'Cancel' }).click()
  await expect(dialog).toBeHidden()
  await expect(projectRow(page, 'Garden')).toBeVisible()

  await projectMenu(page, 'Garden')
  await page.getByRole('menuitem', { name: /^Delete project/ }).click()
  await dialog.getByRole('checkbox', { name: 'Yes, delete all 2 chats' }).check()
  await confirm.click()
  await expect(dialog).toBeHidden()
  await expect(projectRow(page, 'Garden')).toHaveCount(0)
  await expect(chatRow(page, 'Gamma')).toHaveCount(0)
  // the open chat was one of them: a new one takes its place
  await expect(page).toHaveURL(/#chat$/)
  await expect.poll(() => savedProjects(app)).toEqual([])
  await expect
    .poll(async () => (await savedConversations(app)).map((c) => c.title))
    .toEqual(['Alpha'])
})

test.describe('on a phone', () => {
  test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })

  test('a long press opens a chat’s menu as a sheet', async ({ page, app }) => {
    await seed(app)
    await openList(page, app)
    // there's no hover: ⋯ is always there
    await expect(
      chatRow(page, 'Alpha').getByRole('button', { name: 'More actions for Alpha' }),
    ).toBeVisible()

    const row = chatRow(page, 'Alpha')
    const box = (await row.boundingBox())!
    const touch = {
      pointerType: 'touch',
      isPrimary: true,
      pointerId: 1,
      clientX: box.x + 40,
      clientY: box.y + box.height / 2,
    }
    await row.dispatchEvent('pointerdown', touch)
    const sheet = page.getByRole('menu', { name: 'Alpha' })
    await expect(sheet).toBeVisible()
    await row.dispatchEvent('pointerup', touch)
    await sheet.getByRole('menuitem', { name: 'Move to project' }).click()
    await sheet.getByRole('menuitem', { name: /^Garden/ }).click()
    await expect(sheet).toBeHidden()
    await expect.poll(async () => (await projectsOfChats(app)).Alpha).toBe('garden')
  })
})
