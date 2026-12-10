// A conversation's branches: replies written again and questions sent again, beside each other.
import { expect, test } from './fixtures'
import { TEXT_MODEL, chooseModel, lastReply, openConversation, send, storeRequest } from './helpers'

/** A conversation whose first question was sent twice, and whose second question was answered
 * twice: the shown branch ends with the second answer. */
async function seedBranches(base: string) {
  const path = '/conversations/branches'
  await storeRequest(base, path, 'PUT', {
    title: 'Branches',
    created: 1,
    updated: 1,
    promptId: null,
    leaf: 'a2b',
  })
  const messages = [
    ['q1', null, 'user', 'Name a bird'],
    ['a1', 'q1', 'assistant', 'A robin.'],
    ['q1b', null, 'user', 'Name a fish'],
    ['a1b', 'q1b', 'assistant', 'A trout.'],
    ['q2', 'a1b', 'user', 'Another'],
    ['a2', 'q2', 'assistant', 'A pike.'],
    ['a2b', 'q2', 'assistant', 'A perch.'],
  ] as const
  for (const [k, [id, parent, role, content]] of messages.entries()) {
    await storeRequest(base, `${path}/messages/${id}`, 'PUT', {
      parent,
      created: 10 + k,
      role,
      content,
    })
  }
}

const leafOf = async (base: string) =>
  (await (await storeRequest(base, '/conversations/branches')).json()).leaf

test('the switcher shows each branch, keeps the one chosen, and the model is sent it', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await seedBranches(app)
  await page.goto(app)
  await openConversation(page, 'Branches')
  await expect(lastReply(page)).toContainText('A perch.')
  const replySwitch = lastReply(page).locator('.branch-switch')
  await expect(replySwitch).toHaveText('2/2')
  await expect(replySwitch.getByTitle('Next version')).toBeDisabled()

  // the earlier reply, kept after a reload
  await replySwitch.getByTitle('Previous version').click()
  await expect(lastReply(page)).toContainText('A pike.')
  await expect(replySwitch).toHaveText('1/2')
  await expect.poll(() => leafOf(app)).toBe('a2')
  await page.reload()
  await openConversation(page, 'Branches')
  await expect(lastReply(page)).toContainText('A pike.')

  // the other first question: its branch has only its own reply
  const questionSwitch = page.locator('.msg-user__actions .branch-switch')
  await expect(questionSwitch).toHaveText('2/2')
  await questionSwitch.getByTitle('Previous version').click()
  await expect(page.locator('.msg-user')).toHaveCount(1)
  await expect(page.locator('.msg-user')).toContainText('Name a bird')
  await expect(lastReply(page)).toContainText('A robin.')
  await expect(lastReply(page).locator('.branch-switch')).toHaveCount(0)

  // and back: the newest message after it, the second answer, is shown again
  await page.locator('.msg-user__actions .branch-switch').getByTitle('Next version').click()
  await expect(lastReply(page)).toContainText('A perch.')

  // what is sent next is the shown branch
  await send(page, 'One more')
  await expect.poll(() => flm.requests.length).toBe(1)
  const sent = flm.last.messages.map((m) => m.content)
  expect(sent).toEqual(['Name a fish', 'A trout.', 'Another', 'A perch.', 'One more'])
})
