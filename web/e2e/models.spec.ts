import { lastReply, statsOf } from './chat'
import { expect, test } from './fixtures'
import { send, TEXT_MODEL } from './helpers'

test('browse and filter models, then use an installed model in chat', async ({
  page,
  app,
  flm,
}) => {
  await page.goto(app)
  await page.getByRole('button', { name: 'Choose a model' }).click()
  await expect(page.locator('.menu.open')).not.toContainText('Oga')
  await expect(page.locator('.menu.open')).not.toContainText('Embed-Small')
  await page.getByRole('link', { name: 'Manage models…' }).click()
  await expect(page).toHaveURL(/#models$/)

  const qwen = page.getByRole('listitem').filter({ hasText: 'Qwen3:0.6b' })
  const partial = page.getByRole('listitem').filter({ hasText: 'Oga-Hipep' })
  const embedding = page.getByRole('region', { name: 'Other models' }).getByRole('listitem')
  await expect(qwen).toBeVisible()
  await expect(qwen.getByTitle('On disk')).toHaveText('2 B')
  await expect(partial).toContainText('Incomplete')
  await expect(embedding).toContainText('Embeddings')
  await expect(embedding.getByRole('button', { name: /Use/ })).toHaveCount(0)

  await page.getByRole('button', { name: 'Installed', exact: true }).click()
  await expect(qwen).toBeVisible()
  await expect(partial).toBeHidden()
  await page.getByRole('button', { name: 'Not installed', exact: true }).click()
  await expect(qwen).toBeHidden()
  await expect(partial).toBeVisible()
  await page.getByRole('button', { name: 'All', exact: true }).click()
  await page.getByRole('button', { name: 'Reads images', exact: true }).click()
  await expect(embedding).toBeHidden()
  await expect(partial).toBeVisible()
  await page.getByRole('searchbox').fill('no such model')
  await expect(page.getByText('No matching models.')).toBeVisible()

  await page.getByRole('searchbox').fill('0.6b')
  await page.getByRole('button', { name: 'Reads images', exact: true }).click()
  await qwen.getByRole('button', { name: 'Use Qwen3:0.6b' }).click()
  await expect(page).toHaveURL(/#chat$/)
  await send(page, 'hello')
  await expect(statsOf(lastReply(page))).toBeVisible()
  expect(flm.last.model).toBe(TEXT_MODEL)

  await page.getByRole('button', { name: 'Model: Qwen3:0.6b' }).click()
  await page.getByRole('link', { name: 'Manage models…' }).click()
  await expect(qwen).toContainText('In use')
  await expect(qwen).toContainText('Loaded')
})

test('the local catalog is available at a narrow width with flm serve stopped', async ({
  page,
  appWithoutFlm,
}) => {
  await page.setViewportSize({ width: 400, height: 780 })
  await page.goto(appWithoutFlm)
  await page.getByRole('button', { name: 'Choose a model' }).click()
  await page.getByRole('link', { name: 'Manage models…' }).click()
  await expect(page.getByText('You can still browse the local catalog.')).toBeVisible()
  const partial = page.getByRole('listitem').filter({ hasText: 'Oga-Hipep' })
  await expect(partial).toContainText('Incomplete')
  await expect(partial.getByRole('button', { name: /Download/ })).toBeEnabled()
  const row = (await partial.boundingBox())!
  expect(row.x + row.width).toBeLessThan(400)
})

test('download spans navigation and adds the model to the picker', async ({ page, app }) => {
  await page.goto(`${app}/#models`)
  const rail = page.getByRole('navigation', { name: 'Sections' })
  const partial = page.getByRole('listitem').filter({ hasText: 'Oga-Hipep' })
  await expect(partial.locator('.mrow__size')).toBeEmpty()
  await partial.getByRole('button', { name: /Download/ }).click()
  await expect(partial.getByRole('progressbar')).toBeVisible()
  await rail.getByRole('button', { name: 'Chat', exact: true }).click()
  await expect(rail.locator('.rail-progress')).toBeVisible()
  await expect(rail.locator('.rail-progress')).toBeHidden()
  await page.getByRole('button', { name: 'Choose a model' }).click()
  await expect(page.locator('.menu.open').getByRole('button', { name: /Oga-Hipep/ })).toBeVisible()
})

test('a reloaded Models view can stop an active pull', async ({ page, app }) => {
  await page.goto(`${app}/#models`)
  const partial = page.getByRole('listitem').filter({ hasText: 'Oga-Hipep' })
  const start = partial.getByRole('button', { name: /Download/ })
  const stop = partial.getByRole('button', { name: /Stop/ })
  await start.click()
  await expect(stop).toBeVisible()
  await page.reload()
  await stop.click()
  await expect(page.getByText('Download stopped', { exact: false })).toBeVisible()
  await expect(start).toBeEnabled()
  await expect(partial).toContainText('Incomplete')
})

test('a failed download shows the cause in the model row', async ({ page, app }) => {
  await page.goto(`${app}/#models`)
  const row = page.getByRole('listitem').filter({ hasText: 'Broken-Model' })
  await row.getByRole('button', { name: /^Download / }).click()
  await expect(row.getByRole('alert')).toContainText('expected size or hash')
  await expect(row.getByRole('button', { name: /^Retry download/ })).toBeVisible()
  await expect(row).not.toContainText('Incomplete')
  await row.getByText('FastFlowLM output').click()
  await expect(row.getByText(/Download failed \(attempt 4\)/)).toBeVisible()
})

test('a model that FLM reports incompatible stays unavailable for chat', async ({ page, app }) => {
  await page.goto(`${app}/#models`)
  const row = page.getByRole('listitem').filter({ hasText: 'Future-Model' })
  await row.getByRole('button', { name: /^Download / }).click()
  await expect(row).toContainText('Incompatible')
  await expect(row).toContainText('The downloaded config targets FastFlowLM 1.0.15.')
  await expect(row.getByRole('alert')).toHaveCount(0)
  await expect(row.getByRole('button', { name: /^Use / })).toHaveCount(0)
  await expect(row.getByRole('button', { name: /Retry|Download/ })).toHaveCount(0)
  await page.reload()
  await expect(row).toContainText('Incompatible')
  await expect(row).toContainText('This installation runs 1.0.14.')
})

test('removing an installed model confirms and updates the chat picker', async ({ page, app }) => {
  await page.goto(`${app}/#models`)
  const row = page.getByRole('listitem').filter({ hasText: 'Qwen3:0.6b' })
  const remove = row.getByRole('button', { name: 'Remove Qwen3:0.6b' })
  const dialog = page.getByRole('dialog', { name: 'Remove Qwen3:0.6b?' })
  await remove.click()
  await expect(dialog).toContainText('2 B of model files will be removed.')
  await dialog.getByRole('button', { name: 'Cancel' }).click()
  await expect(row.getByRole('button', { name: 'Use Qwen3:0.6b' })).toBeVisible()

  await remove.click()
  await dialog.getByRole('button', { name: 'Remove model' }).click()
  await expect(dialog).toBeHidden()
  await expect(remove).toHaveCount(0)
  await expect(row.getByRole('button', { name: 'Download Qwen3:0.6b' })).toBeVisible()
  await page
    .getByRole('navigation', { name: 'Sections' })
    .getByRole('button', { name: 'Chat', exact: true })
    .click()
  await page.locator('.pickers .picker__btn').first().click()
  const menu = page.locator('.menu.open')
  await expect(menu.getByRole('button', { name: /Hauhau/ })).toBeVisible()
  await expect(menu.getByRole('button', { name: /Qwen3:0.6b/ })).toHaveCount(0)
})
