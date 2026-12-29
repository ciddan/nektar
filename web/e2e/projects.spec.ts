// Projects in the chat list: folders a chat goes into by its ⋯ menu or by dragging, that keep
// the order they're dragged into, that go inside one another, and that take the projects inside
// them with them when deleted, their chats going to the bin.
import type { Locator, Page } from '@playwright/test'
import { chatNamed, chatRowsIn, lastReply } from './chat'
import { expect, test } from './fixtures'
import {
  TEXT_MODEL,
  chooseModel,
  savedBin,
  savedConversations,
  seedConversations,
  send,
  storeRequest,
  showActions,
} from './helpers'
import { settingsSaved } from './saved'

interface SavedProject {
  id: string
  name: string
  parentId: string | null
  count: number
}

const savedProjects = async (app: string) =>
  (await (await storeRequest(app, '/projects')).json()) as SavedProject[]

/** Each saved chat's project, by title. */
async function projectsOfChats(app: string) {
  const saved = (await savedConversations(app)) as { title: string; projectId?: string | null }[]
  return Object.fromEntries(saved.map((c) => [c.title, c.projectId ?? null]))
}

const makeProject = (app: string, id: string, name: string, parent: string | null = null) =>
  storeRequest(app, '/projects/' + id, 'PUT', { name, parent })

/** Each saved project's parent, by name. */
async function parentsOfProjects(app: string) {
  const saved = await savedProjects(app)
  return Object.fromEntries(
    saved.map((p) => [p.name, saved.find((q) => q.id === p.parentId)?.name ?? null]),
  )
}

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
const chatRow = (page: Page, title: string) => chatNamed(list(page), title)
const projectRow = (page: Page, name: string) => list(page).locator('.proj', { hasText: name })
/** what's shown under a project, when it's open */
const under = (page: Page, name: string) =>
  projectRow(page, name).locator('xpath=following-sibling::*[1][contains(@class, "proj__chats")]')
/** the chats shown directly in a project, when it's open */
const chatsIn = (page: Page, name: string) => under(page, name).locator(':scope > .navsession')
/** the names of the projects shown directly inside one, when it's open */
const projectsInside = (page: Page, name: string) =>
  under(page, name)
    .locator(':scope > .proj .proj__name')
    .evaluateAll((all) => all.map((n) => n.textContent?.trim()))
const looseChats = (page: Page) => chatRowsIn(list(page).locator('.navloose'))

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

async function chatMenu(page: Page, title: string) {
  const row = chatRow(page, title)
  await showActions(row, 'More actions for ' + title)
}

async function projectMenu(page: Page, name: string) {
  await showActions(projectRow(page, name), 'Actions for ' + name)
}

/** Drags with the mouse from one place on the page to another, in steps, as a hand does: onto
 * the target's middle, or near its top edge. */
async function drag(page: Page, from: Locator, to: Locator, where: 'middle' | 'top' = 'middle') {
  const a = (await from.boundingBox())!
  // Onto the row as the pointer finds it: the list may still be sliding open over the page, and
  // hover waits until the point lands on the row and not on what the list hasn't uncovered yet.
  await from.hover({ position: { x: 30, y: a.height / 2 } })
  const b = (await to.boundingBox())!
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
  await settingsSaved(app, { openProjects: ['garden'] })

  await openList(page, app)
  await expect.poll(() => titles(chatsIn(page, 'Garden'))).toEqual(['Gamma'])
  await projectRow(page, 'Garden').click()
  await expect(chatsIn(page, 'Garden')).toHaveCount(0)
  await settingsSaved(app, { openProjects: [] })
  await openList(page, app)
  await expect(projectRow(page, 'Garden')).toHaveAttribute('aria-expanded', 'false')
})

test('the Projects and Chats sections fold to their headings, and stay folded', async ({
  page,
  app,
}) => {
  await seed(app)
  await openList(page, app)
  const projectsFold = list(page).getByRole('button', { name: /^Projects/ })
  const chatsFold = list(page).getByRole('button', { name: /^Chats/ })
  await expect(projectRow(page, 'Garden')).toBeVisible()
  await expect(chatRow(page, 'Alpha')).toBeVisible()

  await projectsFold.click()
  await expect(projectsFold).toHaveAttribute('aria-expanded', 'false')
  await expect(projectsFold).toHaveText('Projects 1')
  await expect(projectRow(page, 'Garden')).toHaveCount(0)
  // the count is of the rows the section shows unfolded, the open page's new chat among them
  const loose = await chatRowsIn(list(page).locator('.navloose')).count()
  await chatsFold.click()
  await expect(chatsFold).toHaveText(`Chats ${loose}`)
  await expect(chatRow(page, 'Alpha')).toHaveCount(0)
  // a search still lists what it finds
  await list(page).getByPlaceholder('Search conversations').fill('Beta')
  await expect(chatRow(page, 'Beta')).toBeVisible()
  await list(page).getByPlaceholder('Search conversations').fill('')
  await settingsSaved(app, { projectsFolded: true, chatsFolded: true })

  await openList(page, app)
  await expect(projectRow(page, 'Garden')).toHaveCount(0)
  await expect(chatRow(page, 'Alpha')).toHaveCount(0)
  // a new project opens its section
  await list(page).getByRole('button', { name: 'New project' }).click()
  await expect(projectsFold).toHaveAttribute('aria-expanded', 'true')
  await expect(projectRow(page, 'Garden')).toBeVisible()
  await page.keyboard.press('Escape')
  await chatsFold.click()
  await expect(chatRow(page, 'Alpha')).toBeVisible()
})

test('Ctrl+B shows and hides the chat list', async ({ page, app }) => {
  await seed(app)
  await page.goto(app)
  await expect(list(page)).toBeHidden()
  await page.keyboard.press('Control+b')
  await expect(list(page)).toBeVisible()
  // from the message box too
  await page.locator('.composer textarea').focus()
  await page.keyboard.press('Control+b')
  await expect(list(page)).toBeHidden()
})

test("a project's + starts a chat in it, the main New chat outside any", async ({ page, app }) => {
  await chooseModel(app, TEXT_MODEL)
  await seed(app)
  await openList(page, app)

  // + shows while the pointer is on the row, which may still be sliding in
  await showActions(projectRow(page, 'Garden'), 'New chat in Garden')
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

test('deleting a project asks first, then puts its chats in the bin', async ({ page, app }) => {
  await seed(app)
  await putInProject(app, 'beta', 'garden')
  await page.goto(app + '#chat/gamma')
  await page.getByTitle('Conversations').click()

  await projectMenu(page, 'Garden')
  await page.getByRole('menuitem', { name: /^Delete project/ }).click()
  const dialog = page.getByRole('dialog', { name: 'Delete “Garden”?' })
  await expect(dialog).toBeVisible()
  await expect(dialog).toHaveAccessibleDescription(
    'The project is deleted for good. Its 2 chats go to the bin, where you can restore them for 3 days, into Chats.',
  )
  const going = dialog.getByLabel('Chats that go to the bin').getByRole('listitem')
  await expect(going).toHaveCount(2)
  await expect(going.filter({ hasText: 'Beta' })).toBeVisible()
  await expect(going.filter({ hasText: 'Gamma' })).toBeVisible()
  const confirm = dialog.getByRole('button', { name: 'Delete project' })
  await expect(dialog.getByRole('button', { name: 'Cancel' })).toBeFocused()

  // Cancel keeps it all
  await dialog.getByRole('button', { name: 'Cancel' }).click()
  await expect(dialog).toBeHidden()
  await expect(projectRow(page, 'Garden')).toBeVisible()

  await projectMenu(page, 'Garden')
  await page.getByRole('menuitem', { name: /^Delete project/ }).click()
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
  // its chats wait in the bin
  await expect(list(page).getByRole('button', { name: /^Bin/ })).toContainText('2')
  await expect
    .poll(async () => (await savedBin(app)).map((c) => c.title).toSorted())
    .toEqual(['Beta', 'Gamma'])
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

  test('a long press moves a project into another from its sheet', async ({ page, app }) => {
    await seed(app)
    await makeProject(app, 'recipes', 'Recipes')
    await openList(page, app)

    const row = projectRow(page, 'Recipes')
    const box = (await row.boundingBox())!
    const touch = {
      pointerType: 'touch',
      isPrimary: true,
      pointerId: 1,
      clientX: box.x + 40,
      clientY: box.y + box.height / 2,
    }
    await row.dispatchEvent('pointerdown', touch)
    const sheet = page.getByRole('menu', { name: 'Recipes' })
    await expect(sheet).toBeVisible()
    await row.dispatchEvent('pointerup', touch)
    await sheet.getByRole('menuitem', { name: 'Move to project' }).click()
    await sheet.getByRole('menuitem', { name: /^Garden/ }).click()
    await expect(sheet).toBeHidden()
    await expect.poll(async () => (await parentsOfProjects(app)).Recipes).toBe('Garden')
    await expect.poll(() => projectsInside(page, 'Garden')).toEqual(['Recipes'])
  })
})

/** Garden holds Roses, which holds Climbers; Recipes is alone. Gamma is in Garden. */
async function seedTree(app: string) {
  await seed(app)
  await makeProject(app, 'recipes', 'Recipes')
  await makeProject(app, 'roses', 'Roses', 'garden')
  await makeProject(app, 'climbers', 'Climbers', 'roses')
}

test.describe('inside one another', () => {
  test('a project is made inside another from its menu, three levels at most', async ({
    page,
    app,
  }) => {
    await seed(app)
    await openList(page, app)

    await projectMenu(page, 'Garden')
    await page.getByRole('menuitem', { name: 'New project inside' }).click()
    const name = list(page).getByRole('textbox', { name: 'Project name' })
    await name.fill('Roses')
    await name.press('Enter')
    // it opens Garden, and comes before Garden's chats
    await expect.poll(() => projectsInside(page, 'Garden')).toEqual(['Roses'])
    await expect.poll(() => titles(chatsIn(page, 'Garden'))).toEqual(['Gamma'])
    await expect.poll(() => parentsOfProjects(app)).toEqual({ Garden: null, Roses: 'Garden' })

    await projectMenu(page, 'Roses')
    await page.getByRole('menuitem', { name: 'New project inside' }).click()
    await name.fill('Climbers')
    await name.press('Enter')
    await expect.poll(() => projectsInside(page, 'Roses')).toEqual(['Climbers'])
    await expect
      .poll(() => parentsOfProjects(app))
      .toEqual({ Garden: null, Roses: 'Garden', Climbers: 'Roses' })

    // a third level has no room for a fourth
    await projectMenu(page, 'Climbers')
    await expect(page.getByRole('menuitem', { name: /^New project inside/ })).toBeDisabled()
    await page.keyboard.press('Escape')

    // Garden's count is every chat inside it, at any depth
    const climbers = (await savedProjects(app)).find((p) => p.name === 'Climbers')!
    await putInProject(app, 'beta', climbers.id)
    await openList(page, app)
    await expect(projectRow(page, 'Garden').locator('.proj__count')).toHaveText('2')
  })

  test('a project moves into another by its menu and out to the top, never into itself', async ({
    page,
    app,
  }) => {
    await seedTree(app)
    await openList(page, app)

    await projectMenu(page, 'Recipes')
    await page.getByRole('menuitem', { name: 'Move to project' }).click()
    // Climbers is at the third level: Recipes would be a fourth
    await expect(page.getByRole('menuitem', { name: /^Climbers/ })).toBeDisabled()
    await page.getByRole('menuitem', { name: /^Roses/ }).click()
    await expect(list(page).getByRole('status')).toContainText('Moved to Roses')
    await expect.poll(() => projectsInside(page, 'Roses')).toEqual(['Recipes', 'Climbers'])
    await expect.poll(async () => (await parentsOfProjects(app)).Recipes).toBe('Roses')

    // Garden's own step leaves out itself and everything inside it
    await projectMenu(page, 'Garden')
    await page.getByRole('menuitem', { name: 'Move to project' }).click()
    await expect(page.getByRole('menuitem', { name: /^(Roses|Climbers|Recipes)/ })).toHaveCount(0)
    await page.keyboard.press('Escape')
    await page.keyboard.press('Escape')

    await projectMenu(page, 'Recipes')
    await page.getByRole('menuitem', { name: 'Move to project' }).click()
    await expect(page.getByRole('menuitem', { name: /^Roses/ })).toBeDisabled()
    await page.getByRole('menuitem', { name: 'Move to the top' }).click()
    await expect(list(page).getByRole('status')).toContainText('Moved to the top')
    await expect.poll(async () => (await parentsOfProjects(app)).Recipes).toBeNull()
    await expect(list(page).locator('.navprojects > .proj')).toHaveText([/Recipes/, /Garden/])

    // Undo puts it back inside
    await list(page).getByRole('button', { name: 'Undo' }).click()
    await expect.poll(async () => (await parentsOfProjects(app)).Recipes).toBe('Roses')
    await expect.poll(() => projectsInside(page, 'Roses')).toEqual(['Recipes', 'Climbers'])
  })

  test('dragging puts a project into another and back out, and a chat into one inside', async ({
    page,
    app,
  }) => {
    await seed(app)
    await makeProject(app, 'recipes', 'Recipes')
    await openList(page, app)

    await drag(page, projectRow(page, 'Recipes'), projectRow(page, 'Garden'))
    await expect.poll(async () => (await parentsOfProjects(app)).Recipes).toBe('Garden')
    await expect.poll(() => projectsInside(page, 'Garden')).toEqual(['Recipes'])

    // a chat dragged onto the project inside goes in it
    await drag(page, chatRow(page, 'Alpha'), projectRow(page, 'Recipes'))
    await expect.poll(async () => (await projectsOfChats(app)).Alpha).toBe('recipes')
    await expect.poll(() => titles(chatsIn(page, 'Recipes'))).toEqual(['Alpha'])

    // Garden can't go inside Recipes, which is inside it: the drop does nothing
    await drag(page, projectRow(page, 'Garden'), projectRow(page, 'Recipes'))
    await expect(projectRow(page, 'Garden')).not.toHaveClass(/is-dragged/)
    await expect.poll(() => parentsOfProjects(app)).toEqual({ Garden: null, Recipes: 'Garden' })

    // below the projects is last at the top
    await drag(page, projectRow(page, 'Recipes'), list(page).locator('[data-drop-end]'))
    await expect.poll(async () => (await parentsOfProjects(app)).Recipes).toBeNull()
    await expect(list(page).locator('.navprojects > .proj')).toHaveText([/Garden/, /Recipes/])
    await expect
      .poll(async () => (await savedProjects(app)).map((p) => p.id))
      .toEqual(['garden', 'recipes'])
  })

  test('each project stays folded or open after a reload, inside a folded one too', async ({
    page,
    app,
  }) => {
    await seedTree(app)
    await putInProject(app, 'beta', 'roses')
    await openList(page, app)
    await projectRow(page, 'Garden').click()
    await projectRow(page, 'Roses').click()
    await expect.poll(() => titles(chatsIn(page, 'Roses'))).toEqual(['Beta'])
    await settingsSaved(app, { openProjects: ['garden', 'roses'] })

    await openList(page, app)
    await expect.poll(() => titles(chatsIn(page, 'Roses'))).toEqual(['Beta'])
    await projectRow(page, 'Garden').click()
    await expect(projectRow(page, 'Roses')).toHaveCount(0)
    await settingsSaved(app, { openProjects: ['roses'] })
    await openList(page, app)
    await expect(projectRow(page, 'Roses')).toHaveCount(0)
    await projectRow(page, 'Garden').click()
    await expect.poll(() => titles(chatsIn(page, 'Roses'))).toEqual(['Beta'])
  })

  test('a search and the top bar show the projects a chat is in', async ({ page, app }) => {
    await seedTree(app)
    await putInProject(app, 'beta', 'climbers')
    await page.goto(app + '#chat/beta')
    await expect(
      page.locator('header').getByTitle('In the project Garden / Roses / Climbers'),
    ).toBeVisible()
    await page.getByTitle('Conversations').click()

    await list(page).getByPlaceholder('Search conversations').fill('beta')
    await expect(list(page).locator('.proj')).toHaveCount(0)
    await expect(chatRow(page, 'Beta').locator('.navpath')).toHaveText('Garden / Roses / Climbers')
  })

  test('deleting a project takes the projects inside it, and bins all their chats', async ({
    page,
    app,
  }) => {
    await seedTree(app)
    await putInProject(app, 'beta', 'climbers')
    await openList(page, app)

    await projectMenu(page, 'Garden')
    await page.getByRole('menuitem', { name: /^Delete project/ }).click()
    const dialog = page.getByRole('dialog', {
      name: 'Delete “Garden” and 2 projects inside?',
    })
    await expect(dialog).toBeVisible()
    const inner = dialog.getByLabel('Projects that will be deleted').getByRole('listitem')
    await expect(inner).toHaveText([/Roses\s*0 chats/, /Roses \/ Climbers\s*1 chat/])
    await expect(dialog.getByLabel('Chats that go to the bin').getByRole('listitem')).toHaveCount(2)
    await dialog.getByRole('button', { name: 'Delete projects' }).click()
    await expect(dialog).toBeHidden()

    await expect(list(page).locator('.proj')).toHaveText([/Recipes/])
    await expect
      .poll(async () => (await savedProjects(app)).map((p) => p.name))
      .toEqual(['Recipes'])
    await expect
      .poll(async () => (await savedConversations(app)).map((c) => c.title))
      .toEqual(['Alpha'])
  })
})
