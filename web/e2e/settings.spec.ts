import { readFileSync } from 'node:fs'
import { answerOf, lastReply } from './chat'
import { expect, test } from './fixtures'
import { TEXT_MODEL, chooseModel, send, storeRequest } from './helpers'

test('settings reach FLM and survive a reload', async ({ page, app, flm }) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(`${app}/#settings/model`)
  const reasoning = page.locator('.field', { hasText: 'Reasoning' })
  await reasoning.getByRole('button', { name: 'Off' }).click()
  await expect(reasoning.getByRole('button', { name: 'Off' })).toHaveAttribute(
    'aria-pressed',
    'true',
  )

  await expect
    .poll(async () => (await (await storeRequest(app, '/settings')).json()).reasoning)
    .toBe('none')
  await page.reload()
  await expect(reasoning.getByRole('button', { name: 'Off' })).toHaveAttribute(
    'aria-pressed',
    'true',
  )

  await page.locator('.rail').getByRole('button', { name: 'Chat' }).click()
  await send(page, 'hello')
  await expect(answerOf(lastReply(page))).toHaveText('Hello there!')
  await expect(lastReply(page).locator('.thinking')).toHaveCount(0)
  expect(flm.last.think).toBe(false) // FLM's name for it
})

test('the hummingbird can be hidden', async ({ page, app }) => {
  await page.goto(app)
  await expect(page.locator('.mascot')).toBeVisible()
  await page.goto(`${app}/#settings/general`)
  const field = page.locator('.field', { hasText: 'Hummingbird' })
  await field.getByRole('button', { name: 'Hidden' }).click()
  await page.locator('.rail').getByRole('button', { name: 'Chat' }).click()
  await expect(page.locator('.mascot')).toHaveCount(0)
})

test('the flm serve section is only where Nektar starts flm serve', async ({ page, app }) => {
  await page.goto(`${app}/#settings`)
  await expect(page.locator('.status', { hasText: 'flm serve answers' })).toBeVisible()
  await expect(page.getByRole('button', { name: 'flm serve', exact: true })).toHaveCount(0)
})

test('Nektar starts flm serve, saves its settings, and restarts it with them', async ({
  page,
  appStartingFlm,
}, testInfo) => {
  await page.goto(`${appStartingFlm}/#settings/flm-serve`)
  const card = page.locator('#flm-serve')
  await expect(card.locator('.status')).toHaveText('Running, started by Nektar')
  await expect(page.locator('.status', { hasText: 'flm serve answers' })).toBeVisible()
  await expect(card).toContainText('Nektar stops it when it quits.')

  await card.getByLabel('Power mode').selectOption('balanced')
  await card.getByLabel('Context length').fill('8192')
  await card.getByLabel('Context length').blur()
  await expect(card).toContainText('Restart it to apply the changes.')
  // each change is saved on its own, and the note shows after the first: wait for both
  const config = () => readFileSync(testInfo.outputPath('backend', 'config.toml'), 'utf8')
  await expect
    .poll(config)
    .toBe('[flm_serve]\nstart = true\nctx_len = 8192\npower_mode = "balanced"\n')

  await card.getByRole('button', { name: 'Restart flm serve' }).click()
  await expect(card).toContainText('Nektar stops it when it quits.')
  await expect(card.locator('.status')).toHaveText('Running, started by Nektar')
  await expect(page.locator('.status', { hasText: 'flm serve answers' })).toBeVisible()
  const log = readFileSync(
    testInfo.outputPath('backend', 'state', 'nektar', 'flm-serve.log'),
    'utf8',
  )
  expect(log).toContain('--ctx-len 8192 --pmode balanced')

  await card.getByLabel('Extra arguments').fill('--port 9')
  await card.getByLabel('Extra arguments').blur()
  await expect(card.locator('.serve-problem')).toContainText('Nektar sets the port')
})

test("a model's own sampling settings go with its replies", async ({ page, app, flm }) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(`${app}/#settings/model`)
  const form = page.locator('form.sampling')
  await expect(form).toContainText('Sampling for')
  await expect(form.getByLabel('Temperature')).toHaveAttribute('placeholder', '0.7, as above')
  await form.getByLabel('Temperature').fill('1')
  await form.getByLabel('Top-k').fill('64')
  await form.getByLabel('Top-p').fill('0.95')
  await form.getByRole('button', { name: 'Save' }).click()
  await expect(form).toContainText('Saved.')

  await page.reload()
  await expect(form.getByLabel('Top-k')).toHaveValue('64')
  await expect(form.getByLabel('Min-p')).toHaveValue('')

  // the reply's request, not the title's
  const replyRequest = () => flm.requests.filter((r) => r.max_tokens !== 24).at(-1)
  await page.locator('.rail').getByRole('button', { name: 'Chat' }).click()
  await send(page, 'hello')
  await expect(answerOf(lastReply(page))).toHaveText('Hello there!')
  expect(replyRequest()).toMatchObject({ temperature: 1, top_k: 64, top_p: 0.95 })
  expect(replyRequest()).not.toHaveProperty('min_p')
  expect(replyRequest()).not.toHaveProperty('repetition_penalty')

  // emptied, the temperature is Settings' one again
  await page.locator('.rail').getByRole('button', { name: 'Settings' }).click()
  await page.getByRole('button', { name: 'Model', exact: true }).click()
  await form.getByLabel('Temperature').fill('')
  await form.getByRole('button', { name: 'Save' }).click()
  await expect(form).toContainText('Saved.')
  await page.locator('.rail').getByRole('button', { name: 'Chat' }).click()
  await send(page, 'again')
  await expect(answerOf(lastReply(page))).toHaveText('Hello there!')
  expect(replyRequest()).toMatchObject({ temperature: 0.7, top_k: 64, top_p: 0.95 })
})

test('a tile says how its section stands, and opens it in a drawer that Escape and Back close', async ({
  page,
  app,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(`${app}/#settings`)
  const tile = page.getByRole('button', { name: 'Model', exact: true })
  await expect(tile).toHaveAccessibleDescription(/auto-compaction/)
  await expect(page.getByRole('button', { name: 'flm serve', exact: true })).toHaveCount(0)

  await tile.click()
  const drawer = page.getByRole('dialog', { name: 'Model' })
  await expect(drawer.locator('.field', { hasText: 'Reasoning' })).toBeVisible()
  await expect(page).toHaveURL(/#settings\/model$/)
  await page.keyboard.press('Escape')
  await expect(drawer).toHaveCount(0)
  await expect(page).toHaveURL(/#settings$/)
  await expect(tile).toBeFocused()

  // opening it was a step: Forward opens it again, and Back closes it
  await page.goForward()
  await expect(drawer).toBeVisible()
  await page.goBack()
  await expect(drawer).toHaveCount(0)

  // its own address opens it, and its close button closes it
  await page.goto(`${app}/#settings/web-search`)
  const webSearch = page.getByRole('dialog', { name: 'Web search' })
  await expect(webSearch.locator('#web-search')).toBeVisible()
  await webSearch.getByRole('button', { name: 'Close Web search' }).click()
  await expect(webSearch).toHaveCount(0)
  await expect(page).toHaveURL(/#settings$/)
})

test("telemetry is shown as the config file set it, and is off until it's turned on there", async ({
  page,
  app,
}) => {
  await page.goto(`${app}/#settings`)
  const tile = page.getByRole('button', { name: 'Telemetry', exact: true })
  await expect(tile).toContainText('Off')
  await expect(tile).toHaveAccessibleDescription(/Set in the config file/)
  await tile.click()
  const drawer = page.getByRole('dialog', { name: 'Telemetry' })
  await expect(drawer.getByText(/config\.toml/)).toBeVisible()
  await expect(drawer.locator('dl.settings')).toContainText(/Spans waiting, at most\s*2,048/)
  await expect(drawer.locator('dl.settings')).toContainText(/Traces kept\s*100%/)
  // nothing to change here: it's the file's
  await expect(drawer.locator('input, select, textarea, [role="switch"]')).toHaveCount(0)
})
