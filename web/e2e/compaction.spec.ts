// A conversation that would fill too much of the model's context is compacted: the model
// summarizes its older messages, which stay on screen, and is sent the summary in their place.
import { answerOf, lastReply, questionsIn, repliesIn, statsOf } from './chat'
import { SUMMARY } from './fake-flm'
import { expect, test } from './fixtures'
import {
  TEXT_MODEL,
  chooseModel,
  chooseModelAlone,
  openConversation,
  savedMessages,
  seedConversations,
  send,
} from './helpers'

/** A question of about 6,700 tokens, by the page's guess: a fifth of the fake models' context. */
const longQuestion = (n: number) => `Question ${n}: ` + 'grow '.repeat(4000)

/** Seeds a conversation of `turns` question-and-answer pairs. */
function seed(app: string, title: string, questions: string[]) {
  return seedConversations(app, [
    {
      id: title.toLowerCase().replaceAll(' ', '-'),
      title,
      created: 1,
      messages: questions.flatMap((content, n) => [
        { role: 'user', content },
        { role: 'assistant', content: `Answer ${n + 1}`, finish: 'stop' },
      ]),
    },
  ])
}

const userTexts = (messages: { role: string; content: unknown }[]) =>
  messages.filter((m) => m.role === 'user').map((m) => String(m.content).slice(0, 10))

test('a turn that would overfill the context summarizes the older messages first', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await seed(app, 'Garden plans', [1, 2, 3, 4].map(longQuestion))
  await page.goto(app)
  await openConversation(page, 'Garden plans')
  await send(page, 'What now?')
  await expect(answerOf(lastReply(page))).toHaveText('Hello there!')

  // first the summary, without thinking, of what won't be kept
  expect(flm.requests).toHaveLength(2)
  const [summary, turn] = flm.requests
  expect(summary!.think).toBe(false)
  expect(JSON.stringify(summary!.messages.at(-1))).toContain('Summarize the conversation')
  expect(userTexts(summary!.messages.slice(0, -1))).toEqual([
    'Question 1',
    'Question 2',
    'Question 3',
  ])
  // then the turn: the summary in the system prompt, and only the latest messages
  expect(turn!.messages[0]!.role).toBe('system')
  expect(turn!.messages[0]!.content).toContain(SUMMARY)
  expect(userTexts(turn!.messages)).toEqual(['Question 4', 'What now?'])

  // everything stays on screen, with the cut marked; it opens to show the summary
  await expect(questionsIn(page)).toHaveCount(5)
  const cut = page.locator('details.cut')
  await expect(cut).toHaveCount(1)
  await cut.locator('summary').click()
  await expect(cut).toContainText(SUMMARY)

  // the summary is kept, and goes with the next turns after a reload
  await expect
    .poll(async () => (await savedMessages(app, 'Garden plans')) as { summary?: string }[])
    .toEqual(expect.arrayContaining([expect.objectContaining({ summary: SUMMARY })]))
  await page.reload()
  await openConversation(page, 'Garden plans')
  await send(page, 'And then?')
  await expect(statsOf(repliesIn(page))).toHaveCount(2)
  expect(flm.requests).toHaveLength(3)
  expect(flm.last.messages[0]!.content).toContain(SUMMARY)
  expect(userTexts(flm.last.messages)).toEqual(['Question 4', 'What now?', 'And then?'])
})

test('the context meter summarizes all but the last exchange when clicked', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await seed(app, 'Short chat', ['First question', 'Second question'])
  await page.goto(app)
  await openConversation(page, 'Short chat')
  const meter = page.getByRole('button', { name: /^Context in use/ })
  // the server's count of the conversation, of the model's context
  await expect(meter).toHaveText(/[1-9]\d* \/ 32\.8k/)
  await meter.click()

  await expect(page.locator('details.cut')).toHaveCount(1)
  expect(flm.requests).toHaveLength(1)
  expect(flm.last.think).toBe(false)
  expect(userTexts(flm.last.messages.slice(0, -1))).toEqual(['First ques'])
  // the cut is before the last question
  await expect(page.locator('.thread > *').nth(2)).toHaveClass(/cut/)
  // with nothing more to summarize, it can't be clicked
  await expect(meter).toHaveAttribute('aria-disabled', 'true')

  await send(page, 'Third question')
  await expect(statsOf(repliesIn(page))).toHaveCount(1)
  expect(userTexts(flm.last.messages)).toEqual(['Second que', 'Third ques'])
})

test('a reply that was cut off goes on with Continue', async ({ page, app, flm }) => {
  await chooseModelAlone(app, TEXT_MODEL)
  await page.goto(app)
  await send(page, 'a long one, please')
  await expect(lastReply(page).locator('.trunc')).toHaveText('Cut off')
  await lastReply(page).getByRole('button', { name: 'Continue' }).click()
  await expect(answerOf(lastReply(page))).toHaveText('Hello there!Hello there!')
  await expect(lastReply(page).locator('.trunc')).toHaveCount(0)
  await expect(repliesIn(page)).toHaveCount(1)

  // the reply so far, then the request to go on
  const [question, reply, more] = flm.last.messages
  expect(question).toEqual({ role: 'user', content: 'a long one, please' })
  expect(reply).toMatchObject({ role: 'assistant', content: 'Hello there!' })
  expect(String(more!.content)).toContain('Continue it from exactly where it stopped')
})
