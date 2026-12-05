import { expect, test } from './fixtures'
import { TEXT_MODEL, chooseModel, lastReply, openConversation, send } from './helpers'

test('choose a model and chat', async ({ page, app, flm }) => {
  await page.goto(app)
  await page.getByRole('button', { name: 'Choose a model' }).click()
  await page.locator('.menu.open .menu__item', { hasText: 'Qwen3:0.6b' }).click()
  await expect(page.getByRole('button', { name: 'Qwen3:0.6b' })).toBeVisible()

  await send(page, 'hello')
  await expect(page.locator('.msg-user')).toHaveText('hello')
  await expect(lastReply(page).locator('.md')).toHaveText('Hello there!')
  await expect(lastReply(page).locator('.thinking')).toContainText('Reasoning')
  await expect(lastReply(page).locator('.msg-stats')).toContainText('15.0') // FLM's tok/s
  await expect(page.locator('.top__title')).toHaveText('hello')

  expect(flm.last.model).toBe(TEXT_MODEL)
  expect(flm.last.stream).toBe(true)
  expect(flm.last.messages.at(-1)).toEqual({ role: 'user', content: 'hello' })
})

test('Escape stops a reply', async ({ page, app, flm }) => {
  await chooseModel(page, TEXT_MODEL)
  await page.goto(app)
  await send(page, 'a slow one')
  await expect(lastReply(page).locator('.md')).toContainText('xxx')
  await page.keyboard.press('Escape')
  await expect(lastReply(page)).toContainText('Stopped.')
  await expect.poll(() => flm.disconnects).toBe(1) // FLM saw the reply end
})

test('regenerate replaces the reply', async ({ page, app, flm }) => {
  await chooseModel(page, TEXT_MODEL)
  await page.goto(app)
  await send(page, 'hello')
  await expect(lastReply(page).locator('.msg-stats')).toBeVisible()
  await page.getByTitle('Write the reply again').click()
  await expect.poll(() => flm.requests.length).toBe(2)
  await expect(page.locator('.msg-asst .msg-stats')).toHaveCount(1)
  expect(flm.last.messages.map((m) => m.role)).toEqual(['user'])
})

test('a second turn sends the first, with its reasoning', async ({ page, app, flm }) => {
  await chooseModel(page, TEXT_MODEL)
  await page.goto(app)
  await send(page, 'first')
  await expect(lastReply(page).locator('.msg-stats')).toBeVisible()
  await send(page, 'second')
  await expect(page.locator('.msg-asst .msg-stats')).toHaveCount(2)

  const [first, reply, second] = flm.last.messages
  expect([first, second]).toEqual([
    { role: 'user', content: 'first' },
    { role: 'user', content: 'second' },
  ])
  expect(reply).toEqual({
    role: 'assistant',
    content: 'Hello there!',
    reasoning_content: 'Let me think.',
  })
})

test('conversations survive a reload', async ({ page, app }) => {
  await chooseModel(page, TEXT_MODEL)
  await page.goto(app)
  await send(page, 'remember me')
  await expect(lastReply(page).locator('.msg-stats')).toBeVisible()
  await page.reload()
  await openConversation(page, 'remember me')
  await expect(page.locator('.msg-user')).toHaveText('remember me')
  await expect(lastReply(page).locator('.md')).toHaveText('Hello there!')
})

test('says so when flm serve is not answering', async ({ page, appWithoutFlm }) => {
  await page.goto(appWithoutFlm)
  await page.getByRole('button', { name: 'Choose a model' }).click()
  await expect(page.locator('.menu.open')).toContainText('flm serve is not answering')
  await send(page, 'anyone there?')
  await expect(page.locator('.hint')).toContainText('flm serve is not answering')
  await expect(page.locator('.msg-user')).toHaveCount(0)
})
