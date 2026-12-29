import { expect, test } from './fixtures'
import {
  TEXT_MODEL,
  chooseModel,
  chooseModelAlone,
  lastReply,
  openConversation,
  png,
  savedConversations,
  savedMessages,
  seedConversations,
  send,
  showActions,
} from './helpers'
import { repliesSaved } from './saved'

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

test('a reply whose model breaks off is written again', async ({ page, app, flm }) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  // broken off after some words, then busy for two seconds
  flm.wrong.push({ brokenAfter: 40 }, { status: 429, retryAfter: 2 })
  flm.replyPieces = Array<string>(60).fill('x')
  flm.hold()
  await send(page, 'hello')
  const text = lastReply(page).locator('.md')
  await expect(text).toContainText('xxx')
  flm.release()
  await expect(page.locator('.top')).toContainText('Trying again')
  // what it had written is taken back, and the reply says what it waits for
  await expect(text).toHaveText('')
  await expect(lastReply(page)).toContainText('Trying again')
  await expect(text).toHaveText('x'.repeat(60), { timeout: 10_000 })
  await expect(lastReply(page).locator('.failure')).toHaveCount(0)
  expect(flm.requests).toHaveLength(3)
})

test('Escape stops a reply', async ({ page, app, flm }) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  flm.hold()
  await send(page, 'a slow one')
  await expect(lastReply(page).locator('.md')).toContainText('xxx')
  await page.keyboard.press('Escape')
  await expect(lastReply(page)).toContainText('Stopped.')
  await expect.poll(() => flm.disconnects).toBe(1) // FLM saw the reply end
})

test('another chat can be read while a reply is written, and the reply goes on in its own', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await seedConversations(app, [
    {
      id: 'older',
      title: 'An older chat',
      created: 1,
      messages: [{ role: 'user', content: 'Earlier message' }],
    },
  ])
  await page.goto(app)
  flm.hold()
  await send(page, 'a slow one')
  await expect(lastReply(page).locator('.md')).toContainText('xxx')

  await page.getByTitle('Conversations').click()
  // the chat being answered is marked, and can't be deleted until the reply is saved
  const answered = page.locator('.navsession', { hasText: 'a slow one' })
  await expect(answered.getByTitle('Nektar is answering in this chat')).toBeVisible()
  // the list changes under the pointer as the reply is written: hovered again until ⋯ is clicked
  await showActions(answered, /^More actions for/)
  await expect(page.getByRole('menuitem', { name: 'Rename' })).toBeVisible()
  await expect(page.getByRole('menuitem', { name: 'Delete' })).toHaveCount(0)
  await page.keyboard.press('Escape')
  await page.locator('.navsession', { hasText: 'An older chat' }).click()
  await expect(page.locator('.msg-user')).toHaveText('Earlier message')
  await expect(page.locator('.msg-asst')).toHaveCount(0)

  // here nothing can be stopped, and a message waits for the reply (queue.spec.ts): taken back
  await expect(page.locator('.send')).toHaveAttribute('title', 'Queue the message')
  await expect(page.locator('.dock .hint')).toContainText('answering in another chat')
  await page.keyboard.press('Escape')
  await send(page, 'not yet')
  await expect(page.locator('.msg-user')).toHaveCount(1)
  await page.locator('.queued__turn').getByTitle('Remove it').click()
  await expect(page.locator('.queued__turn')).toHaveCount(0)

  // a new chat can be started too
  await page.locator('.nav-new').click()
  await expect(page.locator('.msg-user')).toHaveCount(0)

  // the reply went on, and is all there when its chat is opened again
  flm.release()
  await expect.poll(() => savedMessages(app, 'a slow one')).toHaveLength(2)
  expect(flm.disconnects).toBe(0)
  expect(flm.requests).toHaveLength(1)
  await answered.click()
  await expect(lastReply(page).locator('.md')).toHaveText('x'.repeat(200))
  await expect(lastReply(page).locator('.msg-stats')).toBeVisible()
})

test('a reply written again takes the old one’s place, which is kept as a branch', async ({
  page,
  app,
  flm,
}) => {
  await chooseModelAlone(app, TEXT_MODEL)
  await page.goto(app)
  await send(page, 'hello')
  await expect(lastReply(page).locator('.msg-stats')).toBeVisible()
  await page.getByTitle('Write the reply again').click()
  await expect.poll(() => flm.requests.length).toBe(2)
  await expect(page.locator('.msg-asst .msg-stats')).toHaveCount(1)
  expect(flm.last.messages.map((m) => m.role)).toEqual(['user'])

  // both replies follow the question; the new one is shown, after a reload too
  await expect.poll(async () => (await savedMessages(app, 'hello')).length).toBe(3)
  // a question and its reply can be saved in the same millisecond: they are told apart by role
  const saved = (await savedMessages(app, 'hello')) as {
    id: string
    parent: string | null
    role: string
  }[]
  const question = saved.find((m) => m.role === 'user')
  const replies = saved.filter((m) => m.role === 'assistant')
  expect(replies.map((r) => r.parent)).toEqual([question!.id, question!.id])
  await page.reload()
  await openConversation(page, 'hello')
  await expect(page.locator('.msg-asst')).toHaveCount(1)
})

test('a second turn sends the first as it was said, without its reasoning', async ({
  page,
  app,
  flm,
}) => {
  await chooseModelAlone(app, TEXT_MODEL)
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
  // the reasoning stays in the page, not in what the model is sent again
  expect(reply).toEqual({ role: 'assistant', content: 'Hello there!' })
  await expect(page.locator('.msg-asst').first()).toContainText('Let me think.')
})

test('conversations survive a reload', async ({ page, app }) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  await send(page, 'remember me')
  await expect(lastReply(page).locator('.msg-stats')).toBeVisible()
  await repliesSaved(app, 'remember me')
  await page.reload()
  await openConversation(page, 'remember me')
  await expect(page.locator('.msg-user')).toHaveText('remember me')
  await expect(lastReply(page).locator('.md')).toHaveText('Hello there!')
})

test('says so when no model runner is answering', async ({ page, appWithoutFlm }) => {
  await page.goto(appWithoutFlm)
  await page.getByRole('button', { name: 'Choose a model' }).click()
  await expect(page.locator('.menu.open')).toContainText('No model runner is answering')
  await send(page, 'anyone there?')
  await expect(page.locator('.hint')).toContainText('No model runner is answering')
  await expect(page.locator('.msg-user')).toHaveCount(0)
})

test('a menu closes when another opens, and on a click elsewhere', async ({ page, app }) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  await send(page, 'hello')
  await expect(lastReply(page).locator('.msg-stats')).toBeVisible()
  const exportMenu = page.locator('.pop', { hasText: 'Markdown (.md)' })
  await page.getByTitle('Export the conversation').click()
  await expect(exportMenu).toHaveClass(/open/)
  // the model's menu opens, and the export menu doesn't stay open beside it
  await page.getByRole('button', { name: /^Model: / }).click()
  await expect(page.locator('.menu.open')).toBeVisible()
  await expect(exportMenu).not.toHaveClass(/open/)
  await lastReply(page).locator('.md').click()
  await expect(page.locator('.menu.open')).toHaveCount(0)
})

test('the first reply has the model name the conversation', async ({ page, app, flm }) => {
  flm.title = 'Title: "Saying hello."'
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  await send(page, 'hello, how are you today?')
  await expect(page.locator('.top__title')).toHaveText('Saying hello')
  await page.getByTitle('Conversations').click()
  await expect(page.locator('.navsession.is-current')).toContainText('Saying hello')

  // asked once, without thinking, after the first exchange as the turn sent it
  expect(flm.titleRequests).toHaveLength(1)
  const asked = flm.titleRequests[0]!
  expect(asked.think).toBe(false)
  expect(asked.messages.map((m) => m.role)).toEqual(['user', 'assistant', 'user'])
  expect(asked.messages[0]).toEqual({ role: 'user', content: 'hello, how are you today?' })
  expect(String(asked.messages[2]!.content)).toContain('Write a title for this conversation')
  await expect
    .poll(async () => (await savedConversations(app)).map((c) => c.title))
    .toEqual(['Saying hello'])

  // only the first reply names it
  await send(page, 'and a second question')
  await expect(page.locator('.msg-asst .msg-stats')).toHaveCount(2)
  expect(flm.titleRequests).toHaveLength(1)
})

test('a name the user gives while the first reply is written stays', async ({ page, app, flm }) => {
  flm.title = 'A model title'
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  flm.hold()
  await send(page, 'a slow one')
  await expect(lastReply(page).locator('.md')).toContainText('xxx')
  await page.getByTitle('Rename the conversation').click()
  await page.getByLabel('Conversation title').fill('My own name')
  await page.getByLabel('Conversation title').press('Enter')
  flm.release()
  await expect(lastReply(page).locator('.msg-stats')).toBeVisible()
  await expect(page.locator('.top__title')).toHaveText('My own name')
  expect(flm.titleRequests).toHaveLength(0)
})

test('a chat with two files of the same content opens, each shown', async ({ page, app }) => {
  const store = (type: string, body: Uint8Array<ArrayBuffer>) =>
    fetch(app + '/store/files', {
      method: 'POST',
      headers: { 'X-Nektar-UI': '1', 'Content-Type': type },
      body,
    }).then(async (r) => ((await r.json()) as { hash: string }).hash)
  const picture = await store('image/png', new Uint8Array(png(8, 6)))
  const same = await store('text/plain', new TextEncoder().encode('same\n'))
  const file = (name: string, hash: string, mime: string) => ({ name, hash, mime, size: 0 })
  await seedConversations(app, [
    {
      id: 'twins',
      title: 'Twins',
      created: 1,
      messages: [
        {
          role: 'user',
          content: 'Two notes of the same words',
          files: [file('a.txt', same, 'text/plain'), file('b.txt', same, 'text/plain')],
        },
        {
          role: 'assistant',
          content: 'Two copies of one picture, and of one note.',
          files: [
            file('first.png', picture, 'image/png'),
            file('second.png', picture, 'image/png'),
            file('one.txt', same, 'text/plain'),
            file('two.txt', same, 'text/plain'),
          ],
        },
      ],
    },
  ])
  await page.goto(app)
  await openConversation(page, 'Twins')
  const reply = lastReply(page)
  await expect(reply.locator('.outchip span')).toHaveText([
    'first.png',
    'second.png',
    'one.txt',
    'two.txt',
  ])
  await expect(reply.locator('.outpic')).toHaveCount(2)
  await expect(page.locator('.msg-user').first()).toContainText('b.txt')
})
