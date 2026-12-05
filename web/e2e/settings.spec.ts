import { expect, test } from './fixtures'
import { TEXT_MODEL, chooseModel, lastReply, send } from './helpers'

test('settings reach FLM and survive a reload', async ({ page, app, flm }) => {
  await chooseModel(page, TEXT_MODEL)
  await page.goto(`${app}/#settings`)
  const reasoning = page.locator('.field', { hasText: 'Reasoning' })
  const systemPrompt = page.locator('.field', { hasText: 'System prompt' }).locator('textarea')
  await reasoning.getByRole('button', { name: 'Off' }).click()
  await systemPrompt.fill('Answer in haiku.')
  await expect(reasoning.getByRole('button', { name: 'Off' })).toHaveAttribute(
    'aria-pressed',
    'true',
  )

  await page.reload()
  await expect(systemPrompt).toHaveValue('Answer in haiku.')
  await expect(reasoning.getByRole('button', { name: 'Off' })).toHaveAttribute(
    'aria-pressed',
    'true',
  )

  await page.locator('.rail').getByRole('button', { name: 'Chat' }).click()
  await send(page, 'hello')
  await expect(lastReply(page).locator('.md')).toHaveText('Hello there!')
  await expect(lastReply(page).locator('.thinking')).toHaveCount(0)
  expect(flm.last.think).toBe(false) // FLM's name for it
  expect(flm.last.messages[0]).toEqual({ role: 'system', content: 'Answer in haiku.' })
})

test('the hummingbird can be hidden', async ({ page, app }) => {
  await page.goto(app)
  await expect(page.locator('.mascot')).toBeVisible()
  await page.goto(`${app}/#settings`)
  const field = page.locator('.field', { hasText: 'Hummingbird' })
  await field.getByRole('button', { name: 'Hidden' }).click()
  await page.locator('.rail').getByRole('button', { name: 'Chat' }).click()
  await expect(page.locator('.mascot')).toHaveCount(0)
})
