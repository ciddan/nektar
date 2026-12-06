// The llama-server Nektar runs, as the desktop app does: started with Nektar's presets, started
// again when a model is added, and set up in Settings' llama.cpp card.
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { expect, test } from './fixtures'
import { ggufFolder } from './gguf'
import { lastReply, send } from './helpers'

test('a model added is given to the llama-server Nektar runs, and answers', async ({
  page,
  appStartingLlama,
}, testInfo) => {
  const folder = ggufFolder(testInfo.outputPath('gguf'))
  await page.goto(appStartingLlama + '/#models')
  await page.getByRole('button', { name: 'llama.cpp', exact: true }).click()
  await page.getByRole('button', { name: 'Add a model' }).click()
  const dialog = page.getByRole('dialog', { name: 'Add a llama.cpp model' })
  await dialog.getByLabel('Folder').fill(folder)
  await dialog.getByRole('button', { name: 'Open' }).click()
  await dialog.getByLabel('Model', { exact: true }).selectOption(join(folder, 'Tiny-Coder.gguf'))
  await dialog.getByLabel('Projector').selectOption('')
  await dialog.getByRole('button', { name: 'Add model' }).click()
  await expect(dialog).toBeHidden()

  // no restart to do by hand: Nektar started the router again with the new presets
  await expect(page.locator('.notice.restart')).toHaveCount(0)
  const row = page.locator('.llama .model-row', { hasText: 'tiny-coder' })
  await row.getByRole('button', { name: /^Use / }).click()
  await send(page, 'hello')
  await expect(lastReply(page).locator('.md')).toHaveText('Hello from llama')
})

test('the llama.cpp card shows the router, saves its settings and starts it again', async ({
  page,
  appStartingLlama,
}, testInfo) => {
  await page.goto(appStartingLlama + '/#settings')
  const card = page.locator('#llama-serve')
  await expect(card.locator('.status')).toHaveText('Running, started by Nektar')
  await expect(card).toContainText(/Runs \/\S+\/target\/debug\/fake-llama-server/)
  await expect(card).toContainText('Nektar stops it when it quits')

  await card.getByLabel('Free a model after').fill('10')
  await card.getByLabel('Free a model after').blur()
  await expect(card.locator('.status')).toHaveText('Running, started by Nektar')
  const config = readFileSync(testInfo.outputPath('backend', 'config.toml'), 'utf8')
  expect(config).toContain('idle_minutes = 10')
  const log = () =>
    readFileSync(testInfo.outputPath('backend', 'state', 'nektar', 'llama-server.log'), 'utf8')
  await expect.poll(log).toContain('--sleep-idle-seconds 600 --load-time 0.3')

  await card.getByLabel('Extra arguments').fill('--port 9')
  await card.getByLabel('Extra arguments').blur()
  await expect(card.locator('.serve-problem')).toContainText('Nektar sets the address')
})

test('without its command, the card says so and Models points there', async ({
  page,
  appStartingLlama,
}, testInfo) => {
  await page.goto(appStartingLlama + '/#settings')
  const card = page.locator('#llama-serve')
  const missing = testInfo.outputPath('no-llama-server')
  await card.getByLabel('Command').fill(missing)
  await card.getByLabel('Command').blur()
  await expect(card.locator('.status')).toHaveText('Stopped with an error')
  await expect(card).toContainText(missing + " isn't a program on this computer.")

  // the rest of Nektar works, and Models says where to look
  await page.goto(appStartingLlama + '/#models')
  await page.getByRole('button', { name: 'llama.cpp', exact: true }).click()
  await expect(page.locator('.llama .notice', { hasText: "isn't a program" })).toBeVisible()
  await expect(page.getByRole('link', { name: 'Open Settings' })).toBeVisible()
})

test('the llama.cpp card is only where Nektar runs llama-server', async ({ page, app }) => {
  await page.goto(app + '/#settings')
  await expect(page.locator('.status', { hasText: 'flm serve answers' })).toBeVisible()
  await expect(page.locator('#llama-serve')).toHaveCount(0)
})
