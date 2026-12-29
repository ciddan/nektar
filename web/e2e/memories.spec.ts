// Memories: what the model keeps between chats. The user writes, edits, removes and restores them
// in Settings; what the model saves is a step with Undo, or a card when it waits for the user.
import type { Page } from '@playwright/test'
import { answerOf, expectOnlyAnswer, lastReply, questionsIn, repliesIn } from './chat'
import { expect, test } from './fixtures'
import {
  TEXT_MODEL,
  chooseModel,
  openWork,
  savedConversations,
  seedConversations,
  send,
  storeRequest,
} from './helpers'
import { repliesSaved } from './saved'

const add = (app: string, line: string, more: object = {}) =>
  storeRequest(app, '/memories', 'POST', { line, details: '', project_id: null, ...more })

async function lines(app: string): Promise<string[]> {
  const listed = await (await storeRequest(app, '/memories')).json()
  return listed.memories.map((m: { line: string }) => m.line)
}

const rows = (page: Page) => page.getByRole('list', { name: 'Memories', exact: true }).locator('li')

test('memories are added, edited, removed and restored in Settings', async ({ page, app }) => {
  await storeRequest(app, '/projects/loom', 'PUT', { name: 'Loom', parent: null })
  await page.goto(app + '/#settings')
  const tile = page.getByRole('button', { name: 'Memories', exact: true })
  await expect(tile).toContainText('0 memories')
  await tile.click()
  const card = page.locator('#memories')
  await expect(card).toContainText('No memories yet.')

  await card.getByRole('button', { name: 'Add memory' }).click()
  await card.getByLabel(/^Memory/).fill('Likes tea')
  await card
    .getByLabel(/^Details/)
    .first()
    .fill('Green, no sugar')
  await card.getByRole('button', { name: 'Add', exact: true }).click()
  await expect(rows(page)).toHaveCount(1)
  await expect(rows(page)).toContainText('Everywhere')
  await rows(page).getByText('Details').click()
  await expect(rows(page)).toContainText('Green, no sugar')
  await expect(tile).toContainText('1 memory')

  // edited in place, and moved to a project
  await card.getByRole('button', { name: 'Edit: Likes tea' }).click()
  await rows(page)
    .getByLabel(/^Memory/)
    .fill('Likes coffee')
  await rows(page)
    .getByLabel(/^Applies/)
    .selectOption('Loom')
  await rows(page).getByRole('button', { name: 'Save' }).click()
  await expect(rows(page)).toContainText('Likes coffee')
  await expect(rows(page)).toContainText('Loom')

  // found by its words, and by where it applies
  await card.getByLabel('Search the memories').fill('boat')
  await expect(card).toContainText('None of the memories match.')
  await card.getByLabel('Search the memories').fill('sugar')
  await expect(rows(page)).toHaveCount(1)
  await card.getByLabel('Memories shown').selectOption('In a chat in no project')
  await expect(rows(page)).toHaveCount(0)
  await card.getByLabel('Memories shown').selectOption('In Loom')
  await expect(rows(page)).toHaveCount(1)

  // removed, back at once; removed again, and restored from those removed
  await card.getByRole('button', { name: 'Remove: Likes coffee' }).click()
  await expect(rows(page)).toHaveCount(0)
  await card.getByRole('button', { name: 'Undo' }).click()
  await expect(rows(page)).toHaveCount(1)
  await card.getByRole('button', { name: 'Remove: Likes coffee' }).click()
  await card.getByText('Removed · 1').click()
  await card.getByRole('button', { name: 'Restore: Likes coffee' }).click()
  await expect(rows(page)).toHaveCount(1)
  await card.getByRole('button', { name: 'Remove: Likes coffee' }).click()
  await card.getByText('Removed · 1').click()
  await card.getByRole('button', { name: 'Delete for good: Likes coffee' }).click()
  await card.getByRole('button', { name: 'Delete for good', exact: true }).click()
  await expect(card.getByText(/^Removed ·/)).toHaveCount(0)
  expect(await lines(app)).toEqual([])
})

test('a line too long is refused with what was written, and the limits are settings', async ({
  page,
  app,
}) => {
  await page.goto(app + '/#settings/memories')
  const card = page.locator('#memories')
  await card.getByLabel(/^A memory's line/).fill('80')
  await card.getByLabel(/^A memory's line/).blur()
  const setting = async (key: string) => (await (await storeRequest(app, '/settings')).json())[key]
  await expect.poll(() => setting('memoryLineChars')).toBe(80)
  await card.getByRole('button', { name: 'Add memory' }).click()
  const line = card.getByLabel(/^Memory/)
  await line.fill('x'.repeat(90))
  await card.getByRole('button', { name: 'Add', exact: true }).click()
  await expect(card.getByRole('alert')).toContainText('longer than Settings allow')
  await expect(line).toHaveValue('x'.repeat(90))
  await card.getByRole('button', { name: 'Cancel' }).click()

  // those over the budget say so
  for (const n of [1, 2, 3, 4, 5, 6, 7, 8, 9]) await add(app, `Fact ${n} ${'y'.repeat(60)}`)
  await card.getByLabel(/^Tokens at a chat's start/).fill('100')
  await card.getByLabel(/^Tokens at a chat's start/).blur()
  await expect(rows(page)).toHaveCount(9)
  await expect(rows(page).getByText("Doesn't fit at a chat's start").first()).toBeVisible()
})

test('what the model remembers is a step with Undo, and other chats have it', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  flm.memoryCalls = [['save_memory', { line: 'Has a cat named Smilla' }]]
  await page.goto(app)
  await send(page, 'My cat is Smilla')
  const reply = lastReply(page)
  await expectOnlyAnswer(reply, 'Hello there!')
  await openWork(reply)
  const step = reply.locator('.wstep', { hasText: 'Remembered' })
  await expect(step).toContainText('Remembered: Has a cat named Smilla')

  // a new chat is given it
  await page.goto(app + '/#settings/memories')
  await expect(rows(page)).toContainText('Has a cat named Smilla')
  await page.locator('.rail').getByRole('button', { name: 'Chat' }).click()
  await page.keyboard.press('Control+Shift+O')
  await send(page, 'Who is Smilla?')
  await expect(answerOf(lastReply(page))).toHaveText('Hello there!')
  expect(JSON.stringify(flm.last.messages[0])).toContain('Has a cat named Smilla')

  // the link leads back to the chat it came from, where it is undone
  await page.goto(app + '/#settings/memories')
  await rows(page).getByRole('link', { name: /^From/ }).click()
  await expect(questionsIn(page)).toContainText('My cat is Smilla')
  await openWork(lastReply(page))
  await step.getByRole('button', { name: /^Undo/ }).click()
  await expect(step).toContainText('undone')
  await expect(step.getByRole('button')).toHaveCount(0)
  expect(await lines(app)).toEqual([])
})

test('after something from outside, what the model saves waits for the user', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await seedConversations(app, [
    {
      id: 'read',
      title: 'Read a page',
      created: 1,
      messages: [
        { role: 'user', content: 'Read it' },
        {
          role: 'assistant',
          content: 'Done.',
          steps: [
            { kind: 'open', state: 'err', url: 'https://example.com', results: [], err: 'x' },
          ],
        },
      ],
    },
  ])
  flm.memoryCalls = [
    ['save_memory', { line: 'The site is example.com' }],
    ['save_memory', { line: 'Owns a boat' }],
  ]
  await page.goto(app + '/#chat/read')
  await send(page, 'Remember the site')
  const card = lastReply(page).getByRole('article', { name: /^Asks to remember/ })
  await expect(card).toContainText('Waiting for you')
  await expect(card).toContainText('The site is example.com')
  expect(await lines(app)).toEqual([])
  await card.getByRole('button', { name: 'Edit' }).click()
  await card.getByLabel(/^Memory/).fill('Reads example.com')
  await card.getByRole('button', { name: 'Save' }).click()
  await expect(card).toContainText('Saved')
  await expect(card.getByRole('button')).toHaveCount(0)
  expect(await lines(app)).toEqual(['Reads example.com'])

  // the next is discarded in Settings
  await send(page, 'And this')
  await expect(card).toContainText('Owns a boat')
  await page.goto(app + '/#settings')
  const tile = page.getByRole('button', { name: 'Memories', exact: true })
  await expect(tile).toContainText('1 waits for you')
  await tile.click()
  const waiting = page.getByRole('region', { name: 'Waiting for you' })
  await waiting.getByRole('button', { name: 'Discard' }).click()
  await expect(waiting).toHaveCount(0)
  expect(await lines(app)).toEqual(['Reads example.com'])
})

test('a chat has its memories turned off in the + menu, and Settings turns them off for all', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await add(app, 'Likes tea')
  await page.goto(app)
  await page.getByRole('button', { name: 'Options' }).click()
  const menu = page.locator('.pop.open')
  await expect(menu.getByRole('button', { name: 'Memories' })).toContainText('On')
  await menu.getByRole('button', { name: 'Memories' }).click()
  await send(page, 'Hello')
  await expect(answerOf(lastReply(page))).toHaveText('Hello there!')
  expect(JSON.stringify(flm.last)).not.toContain('Likes tea')
  await expect.poll(async () => (await savedConversations(app)).length).toBe(1)
  await repliesSaved(app, 'Hello')
  await page.reload()
  await page.getByRole('button', { name: 'Options' }).click()
  await expect(menu.getByRole('button', { name: 'Memories' })).toContainText('Off')
  await menu.getByRole('button', { name: 'Memories' }).click()
  await send(page, 'Again')
  await expect(repliesIn(page)).toHaveCount(2)
  await expect(answerOf(lastReply(page))).toHaveText('Hello there!')
  expect(JSON.stringify(flm.last)).toContain('Likes tea')

  await page.goto(app + '/#settings/memories')
  const all = page.getByRole('group', { name: 'Memories', exact: true })
  await all.getByRole('button', { name: 'Off' }).click()
  await page.locator('.rail').getByRole('button', { name: 'Chat' }).click()
  await page.getByRole('button', { name: 'Options' }).click()
  await expect(menu.getByRole('button', { name: 'Memories' })).toHaveCount(0)
})
