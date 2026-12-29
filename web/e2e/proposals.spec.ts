// Proposals: the model proposes changes to the user's documents, and new ones, with the skill
// that describes their type. Nothing changes until the user approves one, as it is or as they
// edit it; they may reject it instead. A skill only the user chooses isn't offered to the model.
import { answerOf, expectOnlyAnswer, lastReply } from './chat'
import { expect, test } from './fixtures'
import { TEXT_MODEL, chooseModel, openWork, send, storeRequest } from './helpers'
import { repliesSaved } from './saved'

const RECIPES = {
  name: 'Recipes',
  description: 'when the user talks about cooking',
  text: 'A recipe has how many it serves.',
  updated: 1,
  document_type: 'recipe',
}

const QUICHE = { document_type: 'recipe', topic: 'Quiche', document: { serves: 4 }, files: [] }

test('a proposal changes nothing until it is approved', async ({ page, app, flm }) => {
  await chooseModel(app, TEXT_MODEL)
  await storeRequest(app, '/skills/recipes', 'PUT', RECIPES)
  flm.skillCall = 'Recipes'
  flm.proposeCalls = [
    {
      document_type: 'recipe',
      topic: 'Quiche',
      document: { serves: 4, steps: ['bake'] },
      why: 'You told me how you make it.',
    },
  ]
  await page.goto(app)
  await send(page, 'My quiche serves four')
  const reply = lastReply(page)
  await expectOnlyAnswer(reply, 'Hello there!')

  const card = reply.getByRole('article', { name: 'Proposal: recipe Quiche' })
  await expect(card).toContainText('New recipe Quiche')
  await expect(card).toContainText('Waiting for you')
  await expect(card).toContainText('You told me how you make it.')
  await expect(card).toContainText('$.serves 4')
  expect(await (await storeRequest(app, '/documents')).json()).toEqual([])
  await openWork(reply)
  await expect(reply.locator('.wstep', { hasText: 'Proposes' })).toContainText(
    'Proposes a new recipe Quiche',
  )

  await card.getByRole('button', { name: 'Approve', exact: true }).click()
  await expect(card).toContainText('Approved')
  await expect(card).toContainText('Saved as version 1.')
  const documents = await (await storeRequest(app, '/documents')).json()
  expect(documents.map((d: { topic: string }) => d.topic)).toEqual(['Quiche'])

  // settled, as it is after a reload
  await repliesSaved(app, 'My quiche serves four')
  await page.reload()
  await expect(
    lastReply(page).getByRole('article', { name: 'Proposal: recipe Quiche' }),
  ).toContainText('Saved as version 1.')
})

test('a proposal is edited, then approved, and the rest wait on the Documents page', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await storeRequest(app, '/skills/recipes', 'PUT', RECIPES)
  await storeRequest(app, '/documents/q', 'PUT', QUICHE)
  flm.skillCall = 'Recipes'
  const pie = { document_type: 'recipe', topic: 'Pie', document: { serves: 8 }, why: 'a new one' }
  const more = {
    document_type: 'recipe',
    topic: 'Quiche',
    changes: [{ path: '$.serves', value: 6 }],
    why: 'it serves six now',
  }
  flm.proposeCalls = [pie, more]
  await page.goto(app)
  await send(page, 'Two recipes')
  const reply = lastReply(page)
  await expect(reply.getByText('2 proposals wait for you')).toBeVisible()
  const change = reply.getByRole('article', { name: 'Proposal: recipe Quiche' })
  await expect(change).toContainText('Change to recipe Quiche')
  await expect(change).toContainText('$.serves 4 → 6')

  // edited, then approved, in the Documents view
  await change.getByRole('button', { name: 'Edit, then approve' }).click()
  await expect(page).toHaveURL(/#documents$/)
  const editor = page.getByRole('region', { name: 'Document editor' })
  await expect(editor).toContainText("The model's proposal: it serves six now.")
  await expect(editor.getByLabel('Topic')).toBeDisabled()
  await editor.getByLabel('serves', { exact: true }).fill('5')
  await editor.getByRole('button', { name: 'Approve', exact: true }).click()
  await expect(editor).toContainText('Approved as you edited it: version 2.')
  const quiche = await (await storeRequest(app, '/documents/q')).json()
  expect(quiche.document).toEqual({ serves: 5 })

  // the one left waits on the Documents page
  const waiting = page.getByRole('region', { name: 'Proposals' })
  await expect(waiting.getByRole('article')).toHaveCount(1)
  await waiting.getByRole('button', { name: 'Reject', exact: true }).click()
  await expect(waiting).toHaveCount(0)
  expect((await (await storeRequest(app, '/documents')).json()).length).toBe(1)
  const proposals = await (await storeRequest(app, '/proposals')).json()
  expect(proposals).toEqual([])
})

test('a skill only the user chooses is offered to the model only when they choose it', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await storeRequest(app, '/skills/recipes', 'PUT', { ...RECIPES, manual: true })
  await page.goto(app)
  await send(page, 'Hello')
  await expect(answerOf(lastReply(page))).toHaveText('Hello there!')
  const offered = JSON.stringify(flm.last.tools ?? [])
  expect(offered).not.toContain('Recipes')
  expect(offered).not.toContain('propose_document')

  // chosen for a message, its type can be proposed
  flm.proposeCalls = [{ ...QUICHE, why: 'chosen' }]
  await page.getByRole('button', { name: 'Options' }).click()
  await page.locator('.pop.open').getByRole('button', { name: 'Recipes' }).click()
  await send(page, 'Quiche')
  await expect(
    lastReply(page).getByRole('article', { name: 'Proposal: recipe Quiche' }),
  ).toBeVisible()
  expect(JSON.stringify(flm.last.tools)).toContain('propose_document')
})

test('the skill editor sets the documents a skill describes, and that only the user chooses it', async ({
  page,
  app,
}) => {
  await storeRequest(app, '/skills/recipes', 'PUT', RECIPES)
  await storeRequest(app, '/skills/other', 'PUT', {
    ...RECIPES,
    name: 'Other',
    document_type: undefined,
    updated: 0,
  })
  await page.goto(app + '#skills')
  await page.getByRole('button', { name: /^Other/ }).click()
  const editor = page.getByRole('region', { name: 'Skill editor' })
  const type = editor.getByLabel(/Documents it describes/)
  await type.fill('Recipe')
  await type.press('Tab')
  await expect(editor).toContainText('Recipes describes recipe documents already')
  await type.fill('Character bible')
  await type.press('Tab')
  await expect(type).toHaveValue('character_bible')
  await editor.getByLabel(/Only when I choose it/).check()
  await expect
    .poll(async () => {
      const skills = await (await storeRequest(app, '/skills')).json()
      return skills.find((s: { id: string }) => s.id === 'other')
    })
    .toMatchObject({ document_type: 'character_bible', manual: true })
})

test('the proposals of a reply are rejected all at once', async ({ page, app, flm }) => {
  await chooseModel(app, TEXT_MODEL)
  await storeRequest(app, '/skills/recipes', 'PUT', RECIPES)
  flm.skillCall = 'Recipes'
  flm.proposeCalls = [
    { document_type: 'recipe', topic: 'Pie', document: { serves: 8 }, why: 'one' },
    { document_type: 'recipe', topic: 'Soup', document: { serves: 2 }, why: 'two' },
  ]
  await page.goto(app)
  await send(page, 'Two recipes')
  const reply = lastReply(page)
  await expect(reply.getByText('2 proposals wait for you')).toBeVisible()
  await reply.getByRole('button', { name: 'Reject all' }).click()
  await expect(reply.getByRole('article').filter({ hasText: 'Rejected' })).toHaveCount(2)
  await expect(reply.getByText('2 proposals wait for you')).toHaveCount(0)
  expect(await (await storeRequest(app, '/documents')).json()).toEqual([])
})
