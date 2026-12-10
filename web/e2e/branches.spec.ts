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

/** A line of messages: a bird asked for and named, a summary of an earlier talk on the answer,
 * then a second question and its answer. */
async function seedLine(base: string) {
  const path = '/conversations/line'
  await storeRequest(base, path, 'PUT', {
    title: 'Line',
    created: 1,
    updated: 1,
    promptId: null,
    leaf: 'a2',
  })
  const messages = [
    ['q1', null, 'user', 'Name a bird', undefined],
    ['a1', 'q1', 'assistant', 'A robin.', 'They talked about gardens.'],
    ['q2', 'a1', 'user', 'Another', undefined],
    ['a2', 'q2', 'assistant', 'A wren.', undefined],
  ] as const
  for (const [k, [id, parent, role, content, summary]] of messages.entries()) {
    await storeRequest(base, `${path}/messages/${id}`, 'PUT', {
      parent,
      created: 10 + k,
      role,
      content,
      ...(summary ? { summary } : {}),
    })
  }
}

const savedLine = async (base: string) =>
  (await (await storeRequest(base, '/conversations/line')).json()) as {
    leaf: string | null
    messages: { id: string; parent: string | null; summary?: string }[]
  }

test('a deleted message goes alone: the ones after it stay, with its summary', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await seedLine(app)
  await page.goto(app)
  await openConversation(page, 'Line')
  const first = page.locator('.msg-asst').first()
  await expect(first).toContainText('A robin.')

  // asked first; Cancel keeps it
  await first.getByTitle('Delete this message').click()
  await expect(first.getByRole('group', { name: 'Delete this message?' })).toBeVisible()
  await first.getByRole('button', { name: 'Cancel' }).click()
  await expect(page.locator('.msg-asst')).toHaveCount(2)

  await first.getByTitle('Delete this message').click()
  await first.getByRole('button', { name: 'Delete', exact: true }).click()
  await expect(page.locator('.msg-asst')).toHaveCount(1)
  await expect(page.locator('.msg-user')).toHaveCount(2)
  await expect
    .poll(async () => (await savedLine(app)).messages.map((m) => [m.id, m.parent, m.summary]))
    .toEqual([
      ['q1', null, undefined],
      ['q2', 'q1', 'They talked about gardens.'],
      ['a2', 'q2', undefined],
    ])

  // the last reply: the shown branch ends at its question, after a reload too
  await lastReply(page).getByTitle('Delete this message').click()
  await lastReply(page).getByRole('button', { name: 'Delete', exact: true }).click()
  await expect(page.locator('.msg-asst')).toHaveCount(0)
  await expect.poll(async () => (await savedLine(app)).leaf).toBe('q2')
  await page.reload()
  await openConversation(page, 'Line')
  await expect(page.locator('.msg-user')).toHaveCount(2)

  // the summary stands in for what came before it, and the two questions go as one
  await send(page, 'And a third')
  await expect.poll(() => flm.requests.length).toBe(1)
  const sent = flm.last.messages
  expect(sent[0]!.role).toBe('system')
  expect(String(sent[0]!.content)).toContain('They talked about gardens.')
  expect(sent.slice(1).map((m) => [m.role, m.content])).toEqual([
    ['user', 'Another\n\nAnd a third'],
  ])
})

test('a question’s actions show when it is hovered, and it can be deleted', async ({
  page,
  app,
}) => {
  await seedLine(app)
  await page.goto(app)
  await openConversation(page, 'Line')
  const question = page.locator('.turn-user').first()
  const actions = question.locator('.on-hover')
  await page.mouse.move(0, 0)
  await expect(actions).toHaveCSS('opacity', '0')
  await question.hover()
  await expect(actions).toHaveCSS('opacity', '1')
  await question.getByTitle('Delete this message').click()
  await question.getByRole('button', { name: 'Delete', exact: true }).click()
  await expect(page.locator('.msg-user').first()).toContainText('Another')
  await expect
    .poll(async () => (await savedLine(app)).messages.map((m) => [m.id, m.parent]))
    .toEqual([
      ['a1', null],
      ['q2', 'a1'],
      ['a2', 'q2'],
    ])
})
