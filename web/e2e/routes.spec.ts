import { lastReply, questionsIn, repliesIn } from './chat'
import { expect, test } from './fixtures'
import {
  TEXT_MODEL,
  chooseModel,
  openConversation,
  savedConversations,
  seedConversations,
  seedLine,
  send,
} from './helpers'
import { repliesSaved } from './saved'

/** The page shows a new chat: no messages, and its title. */
async function expectNewChat(page: import('@playwright/test').Page) {
  await expect(page.locator('.app')).toHaveAttribute('data-chat', 'off')
  await expect(repliesIn(page)).toHaveCount(0)
}

test('a chat keeps its address, and a refresh opens it again', async ({ page, app }) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app + '/#chat')
  await expectNewChat(page)
  await send(page, 'remember this one')
  await expect(lastReply(page)).toContainText('Hello there!')
  await expect.poll(async () => (await savedConversations(app)).length).toBe(1)
  const [saved] = await savedConversations(app)
  await expect(page).toHaveURL(new RegExp(`#chat/${saved!.id}$`))

  await repliesSaved(app, 'remember this one')
  await page.reload()
  await expect(questionsIn(page)).toContainText('remember this one')
  await expect(lastReply(page)).toContainText('Hello there!')
  await expect(page).toHaveURL(new RegExp(`#chat/${saved!.id}$`))
})

test('back and forward move between the conversations opened', async ({ page, app }) => {
  await seedLine(app)
  await seedConversations(app, [
    {
      id: 'garden',
      title: 'Garden',
      created: 100,
      messages: [
        { role: 'user', content: 'What grows in shade?' },
        { role: 'assistant', content: 'Ferns.' },
      ],
    },
  ])
  await page.goto(app + '/#chat/line')
  await expect(lastReply(page)).toContainText('A wren.')

  await openConversation(page, 'Garden')
  await expect(lastReply(page)).toContainText('Ferns.')
  await expect(page).toHaveURL(/#chat\/garden$/)

  await page.getByTitle('Conversations').click()
  await page.getByRole('button', { name: 'New chat' }).click()
  await expectNewChat(page)
  await expect(page).toHaveURL(/#chat$/)

  await page.goBack()
  await expect(lastReply(page)).toContainText('Ferns.')
  await page.goBack()
  await expect(lastReply(page)).toContainText('A wren.')
  await expect(page).toHaveURL(/#chat\/line$/)
  await page.goForward()
  await expect(lastReply(page)).toContainText('Ferns.')
  await page.goForward()
  await expectNewChat(page)

  // another view, and back to the chat: the conversation stays
  await page.goBack()
  await expect(lastReply(page)).toContainText('Ferns.')
  await page.getByRole('button', { name: 'Settings' }).click()
  await expect(page).toHaveURL(/#settings$/)
  await page.getByRole('button', { name: 'Chat', exact: true }).click()
  await expect(page).toHaveURL(/#chat\/garden$/)
  await expect(lastReply(page)).toContainText('Ferns.')
})

test('a bare #chat is a new chat', async ({ page, app }) => {
  await seedLine(app)
  await page.goto(app + '/#chat/line')
  await expect(lastReply(page)).toContainText('A wren.')

  await page.goto(app + '/#chat')
  await expectNewChat(page)
  await page.reload()
  await expectNewChat(page)
  await expect(page).toHaveURL(/#chat$/)
})

test('an unknown conversation falls back to a new chat', async ({ page, app }) => {
  await chooseModel(app, TEXT_MODEL)
  const opened: string[] = []
  page.on('request', (request) => {
    if (request.url().includes('/store/conversations/no-such-chat')) opened.push(request.url())
  })
  await page.goto(app + '/#chat/no-such-chat')
  await expect(page).toHaveURL(/#chat$/)
  await expectNewChat(page)
  await expect(page.getByText('Couldn’t open the conversation.')).toHaveCount(0)
  expect(opened).toHaveLength(1)

  // and the new chat works as one
  await send(page, 'a fresh start')
  await expect(lastReply(page)).toContainText('Hello there!')
  await expect(page).toHaveURL(/#chat\/[0-9a-f-]{36}$/)
})

test('Ctrl+Shift+O starts a new chat, ready to write in, from any view', async ({ page, app }) => {
  await seedLine(app)
  await page.goto(app + '/#chat/line')
  await expect(lastReply(page)).toContainText('A wren.')

  await page.keyboard.press('Control+Shift+O')
  await expectNewChat(page)
  await expect(page).toHaveURL(/#chat$/)
  await expect(page.getByPlaceholder('Write a message...')).toBeFocused()
  await page.goBack()
  await expect(lastReply(page)).toContainText('A wren.')

  await page.getByRole('button', { name: 'Settings' }).click()
  await page.keyboard.press('Control+Shift+O')
  await expect(page).toHaveURL(/#chat$/)
  await expectNewChat(page)
  await expect(page.getByPlaceholder('Write a message...')).toBeFocused()
})
