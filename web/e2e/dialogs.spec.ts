// What every dialog that asks before something is deleted has in common (ConfirmDialog.svelte): it
// stays while it does it, says why it couldn't, and has forgotten that when it asks again. And the
// question asked in place of a button (AskInPlace.svelte).
import type { Page } from '@playwright/test'
import { lastReply, questionTurns, questionsIn, repliesIn } from './chat'
import { expect, test } from './fixtures'
import {
  TEXT_MODEL,
  VISION_MODEL,
  chooseModel,
  openConversation,
  png,
  seedConversations,
  send,
} from './helpers'

/** Holds what the page sends to `path` with `method`; the answer lets the first of it go on, or
 * refuses it with a reason. */
async function hold(page: Page, method: string, path: RegExp) {
  let answer!: (refusal: string | null) => void
  const answered = new Promise<string | null>((resolve) => (answer = resolve))
  let first = true
  await page.route(path, async (route) => {
    if (route.request().method() !== method || !first) return route.fallback()
    first = false
    const refusal = await answered
    if (refusal === null) return route.fallback()
    return route.fulfill({ status: 409, json: { error: { message: refusal } } })
  })
  return answer
}

test('a model being removed keeps its dialog open, and a refusal is said in it', async ({
  page,
  app,
}) => {
  const answer = await hold(page, 'POST', /\/flm\/remove$/)
  const look = await hold(page, 'GET', /\/flm\/remove\?/)
  await page.goto(`${app}/#models`)
  const row = page.getByRole('listitem').filter({ hasText: 'Qwen3:0.6b' })
  const dialog = page.getByRole('dialog', { name: 'Remove Qwen3:0.6b?' })
  await row.getByRole('button', { name: 'Remove Qwen3:0.6b' }).click()
  await expect(dialog.getByRole('button', { name: 'Cancel' })).toBeFocused()
  // not before it is known what goes
  await expect(dialog).toContainText('Checking the model files…')
  await expect(dialog.getByRole('button', { name: 'Remove model' })).toBeDisabled()
  look(null)
  await dialog.getByRole('button', { name: 'Remove model' }).click()

  await expect(dialog.getByRole('button', { name: 'Removing…' })).toBeDisabled()
  await expect(dialog.getByRole('button', { name: 'Cancel' })).toBeDisabled()
  await page.keyboard.press('Escape')
  await expect(dialog).toBeVisible()

  answer('The model is in use.')
  await expect(dialog.getByRole('alert')).toHaveText('The model is in use.')
  await expect(dialog.getByRole('button', { name: 'Cancel' })).toBeEnabled()

  // asked again, it has nothing to say yet
  await page.keyboard.press('Escape')
  await expect(dialog).toBeHidden()
  await row.getByRole('button', { name: 'Remove Qwen3:0.6b' }).click()
  await expect(dialog).toContainText('of model files will be removed.')
  await expect(dialog.getByRole('alert')).toHaveCount(0)
})

test('files being deleted keep their dialog open, and a refusal is said in it', async ({
  page,
  app,
}) => {
  await chooseModel(app, VISION_MODEL)
  await page.goto(app)
  const picture = { name: 'orange.png', mimeType: 'image/png', buffer: png(64, 48) }
  await page.locator("input[type=file][accept='image/*']").setInputFiles(picture)
  await expect(page.locator('.cchip img.thumb')).toHaveCount(1)
  await send(page, 'Look at it.')
  await expect(questionsIn(page).locator('.msgimg')).toHaveCount(1)

  await page.getByRole('button', { name: 'Files', exact: true }).click()
  const row = page.locator('.file-row')
  await row.hover()
  await row.getByRole('button', { name: /^Delete / }).click()
  const dialog = page.locator('dialog.files-delete')
  const answer = await hold(page, 'POST', /\/files\/delete$/)
  await dialog.getByRole('button', { name: 'Delete file' }).click()
  await expect(dialog.getByRole('button', { name: 'Delete file' })).toBeDisabled()
  await expect(dialog.getByRole('button', { name: 'Cancel' })).toBeDisabled()
  await page.keyboard.press('Escape')
  await expect(dialog).toBeVisible()

  answer('The disk is read only.')
  await expect(dialog.getByRole('alert')).toHaveText('The disk is read only.')
  await expect(row).toHaveCount(1)
  // and once more, as the refusal may pass
  await dialog.getByRole('button', { name: 'Delete file' }).click()
  await expect(dialog).toBeHidden()
  await expect(row).toHaveCount(0)
})

test('Escape in the fork dialog stops the summary it waits for', async ({ page, app, flm }) => {
  flm.hold(0)
  await chooseModel(app, TEXT_MODEL)
  const messages = [
    { role: 'user', content: 'A slow start' },
    { role: 'assistant', content: 'Indeed.', finish: 'stop' },
    { role: 'user', content: 'Go on' },
  ]
  await seedConversations(app, [{ id: 'slow', title: 'Slow', created: 1, messages }])
  await page.goto(app)
  await openConversation(page, 'Slow')
  const question = questionTurns(page).nth(1)
  await question.hover()
  await question.getByTitle('Fork the conversation').click()
  const dialog = page.getByRole('dialog', { name: 'Fork the conversation' })
  await dialog.getByLabel('From here').check()
  await dialog.getByLabel('Start with a summary of the earlier messages').check()
  await dialog.getByRole('button', { name: 'Fork' }).click()
  await expect(dialog.getByRole('status')).toHaveText('Summarizing the earlier messages')
  await page.keyboard.press('Escape')
  await expect(dialog).toBeHidden()
  await expect.poll(() => flm.disconnects).toBe(1)
})

test('changes let go of make way for the new document that was asked for', async ({
  page,
  app,
}) => {
  await page.goto(app + '#documents')
  const fresh = page.getByRole('dialog', { name: 'New document' })
  await page.getByRole('button', { name: 'New document' }).click()
  await fresh.getByLabel('Type').fill('recipe')
  await fresh.getByLabel('Topic').fill('Waffles')
  await fresh.getByRole('button', { name: 'Make it' }).click()
  const editor = page.getByRole('region', { name: 'Document editor' })
  await expect(editor.getByLabel('Topic')).toHaveValue('Waffles')
  await editor.getByLabel('Topic').fill('Pancakes')

  await page.getByRole('button', { name: 'New document' }).click()
  const leave = page.getByRole('dialog', { name: 'Discard your changes?' })
  await expect(leave).toContainText("Waffles has changes that aren't saved.")
  await leave.getByRole('button', { name: 'Keep editing' }).click()
  await expect(editor.getByLabel('Topic')).toHaveValue('Pancakes')

  await page.getByRole('button', { name: 'New document' }).click()
  await leave.getByRole('button', { name: 'Discard changes' }).click()
  await expect(leave).toBeHidden()
  await expect(fresh).toBeVisible()
  await fresh.getByLabel('Topic').fill('Crepes')
  await expect(editor.getByLabel('Topic')).toHaveValue('Waffles')
})

test('Escape takes back the question of a message, and leaves the reply being written', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  const messages = [
    { role: 'user', content: 'Is it raining?' },
    { role: 'assistant', content: 'No.' },
  ]
  await seedConversations(app, [{ id: 'rain', title: 'Rain', created: 1, messages }])
  await page.goto(app)
  await openConversation(page, 'Rain')
  const reply = repliesIn(page).first()
  await reply.hover()
  await reply.getByTitle('Delete this message').click()
  const ask = page.getByRole('group', { name: 'Delete this message?' })
  await expect(ask.getByRole('button', { name: 'Cancel' })).toBeFocused()

  // a reply starts meanwhile, as one of another device's may
  flm.hold()
  await send(page, 'slow, please')
  await expect(page.locator('.msg-asst.live')).toBeVisible()
  await ask.getByRole('button', { name: 'Cancel' }).focus()
  await page.keyboard.press('Escape')
  await expect(ask).toHaveCount(0)
  // to its end, all 200 pieces of it
  flm.release()
  await expect(page.locator('.msg-asst.live')).toHaveCount(0)
  await expect(lastReply(page)).toContainText('x'.repeat(200))
})
