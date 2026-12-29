// What the cards that wait for the user have in common (ApprovalCard.svelte): a frame of their own
// while they wait, a reason when an answer didn't get through, and no buttons once it did.
import { lastReply } from './chat'
import { expect, test } from './fixtures'
import { TEXT_MODEL, chooseModel, send, storeRequest } from './helpers'

test('a card waits until its answer gets through, says why it did not, and then is settled', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await storeRequest(app, '/skills/recipes', 'PUT', {
    name: 'Recipes',
    description: 'when the user talks about cooking',
    text: 'A recipe has how many it serves.',
    updated: 1,
    document_type: 'recipe',
  })
  flm.skillCall = 'Recipes'
  flm.proposeCalls = [
    { document_type: 'recipe', topic: 'Quiche', document: { serves: 4 }, why: 'you said so' },
  ]
  let refused = false
  await page.route(/\/proposals\/[^/]+\/approve$/, async (route) => {
    if (refused) return route.fallback()
    refused = true
    await route.fulfill({ status: 409, json: { error: { message: 'It is being saved.' } } })
  })
  await page.goto(app)
  await send(page, 'My quiche serves four')
  const card = lastReply(page).getByRole('article', { name: 'Proposal: recipe Quiche' })
  await expect(card).toHaveClass(/\bwaiting\b/)

  const approve = card.getByRole('button', { name: 'Approve', exact: true })
  await approve.click()
  await expect(card.getByRole('alert')).toHaveText('Couldn’t approve it. It is being saved.')
  await expect(card).toHaveClass(/\bwaiting\b/)

  await approve.click()
  await expect(card).toContainText('Saved as version 1.')
  await expect(card).not.toHaveClass(/\bwaiting\b/)
  await expect(card.getByRole('alert')).toHaveCount(0)
  await expect(card.getByRole('button')).toHaveCount(0)
})
