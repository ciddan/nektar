// ComfyUI on the same GPU as llama.cpp's models: side by side, or handing the GPU over, from
// Settings' ComfyUI card; and a chat that waits while ComfyUI has work.
import { existsSync, readFileSync } from 'node:fs'
import { createServer } from 'node:http'
import type { Page } from '@playwright/test'
import { answerOf, lastReply } from './chat'
import { expect, test } from './fixtures'
import { chooseModel, send, storeRequest } from './helpers'

/** A stand-in ComfyUI: a workflow running until `busy` is false, and the frees it was asked for. */
async function fakeComfy() {
  const comfy = { busy: true, frees: 0, url: '', close: () => {} }
  const server = createServer((req, res) => {
    res.setHeader('content-type', 'application/json')
    if (req.url === '/queue') {
      const running = comfy.busy ? [[0, 'a-prompt', {}, {}, []]] : []
      res.end(JSON.stringify({ queue_running: running, queue_pending: [] }))
    } else if (req.url === '/free') {
      comfy.frees++
      res.end()
    } else if (req.url === '/system_stats') {
      res.end(JSON.stringify({ devices: [{ name: 'cuda:0', torch_vram_total: 0 }] }))
    } else {
      res.statusCode = 404
      res.end('{}')
    }
  })
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve))
  const address = server.address()
  if (!address || typeof address === 'string') throw new Error('no address')
  comfy.url = `http://127.0.0.1:${address.port}`
  comfy.close = () => server.close()
  return comfy
}

async function handOverTo(page: Page, app: string, comfyUrl: string) {
  await page.goto(app + '/#settings/comfyui')
  const card = page.locator('#comfyui')
  await card.getByLabel('Address').fill(comfyUrl)
  await card.getByLabel('Address').blur()
  await card.getByRole('button', { name: 'Hand over' }).click()
  await expect(card.getByRole('button', { name: 'Hand over' })).toHaveAttribute(
    'aria-pressed',
    'true',
  )
  return card
}

test('how many workflows the model may run in one answer is kept within bounds', async ({
  page,
  appWithLlama,
}) => {
  await page.goto(appWithLlama + '/#settings/comfyui')
  const runs = page.locator('#comfyui').getByLabel('Workflow runs in one answer')
  await expect(runs).toHaveValue('4')
  const stored = async () =>
    (await (await storeRequest(appWithLlama, '/settings')).json()).imageRuns

  await runs.fill('500')
  await runs.blur()
  await expect(runs).toHaveValue('100')
  await expect.poll(stored).toBe(100)
  await runs.fill('30')
  await runs.blur()
  await expect.poll(stored).toBe(30)
  await page.reload()
  await expect(runs).toHaveValue('30')

  await runs.fill('0')
  await runs.blur()
  await expect(runs).toHaveValue('1')
  await expect.poll(stored).toBe(1)
})

test('the ComfyUI card shares the GPU side by side, or hands it over to ComfyUI', async ({
  page,
  appWithLlama,
}, testInfo) => {
  // its own card, not llama.cpp's
  await page.goto(appWithLlama + '/#settings/llama-serve')
  await expect(page.locator('#llama-serve')).toBeVisible()
  await expect(page.locator('#llama-serve')).not.toContainText('Sharing the GPU')
  await page.goto(appWithLlama + '/#settings/comfyui')
  const card = page.locator('#comfyui')
  await expect(card.getByRole('button', { name: 'Side by side' })).toHaveAttribute(
    'aria-pressed',
    'true',
  )
  // nothing to hand over to without ComfyUI's address
  await expect(card.getByRole('button', { name: 'Hand over' })).toBeDisabled()
  // and no prompt cache to keep side by side
  const keepCache = card.locator('.field', { hasText: 'Keep the prompt cache' })
  await expect(keepCache.getByRole('button', { name: 'On' })).toBeDisabled()
  await expect(keepCache.getByRole('button', { name: 'Off' })).toBeDisabled()

  await handOverTo(page, appWithLlama, 'http://127.0.0.1:8188')
  await expect(card).toContainText('nektar_gpu extension')
  const config = () => readFileSync(testInfo.outputPath('backend', 'config.toml'), 'utf8')
  await expect.poll(config).toContain('hand_over = true')
  expect(config()).toContain('comfyui = "http://127.0.0.1:8188"')

  // handing over, the prompt cache is kept unless it's turned off
  await expect(keepCache.getByRole('button', { name: 'On' })).toHaveAttribute(
    'aria-pressed',
    'true',
  )
  await expect(keepCache).toContainText("waits on disk in Nektar's data folder")
  await keepCache.getByRole('button', { name: 'Off' }).click()
  await expect.poll(config).toContain('keep_cache = false')
  await expect(card.getByLabel('Kept from the latest')).toBeHidden()
  await keepCache.getByRole('button', { name: 'On' }).click()
  await expect.poll(config).not.toContain('keep_cache')

  // chosen from the latest requests: written only when it isn't the default
  const keepFrom = card.getByLabel('Kept from the latest')
  await expect(keepFrom).toHaveValue('16')
  await keepFrom.fill('3')
  await keepFrom.blur()
  await expect.poll(config).toContain('keep_cache_from = 3')
  await keepFrom.fill('16')
  await keepFrom.blur()
  await expect.poll(config).not.toContain('keep_cache_from')

  // the tiny VAE's previews unless it says otherwise: written only when it isn't the default
  const previews = card.locator('.field', { hasText: 'Previews' })
  await expect(previews.getByRole('button', { name: 'Tiny VAE' })).toHaveAttribute(
    'aria-pressed',
    'true',
  )
  await previews.getByRole('button', { name: 'As ComfyUI starts' }).click()
  await expect.poll(config).toContain('comfyui_previews = "comfyui"')
  await previews.getByRole('button', { name: 'Tiny VAE' }).click()
  await expect.poll(config).not.toContain('comfyui_previews')

  // without the address, side by side again
  await card.getByLabel('Address').fill('')
  await card.getByLabel('Address').blur()
  await expect(card.getByRole('button', { name: 'Side by side' })).toHaveAttribute(
    'aria-pressed',
    'true',
  )
  await expect.poll(config).not.toContain('hand_over')
})

test("without llama.cpp, the ComfyUI card still takes ComfyUI's address", async ({
  page,
  app,
}, testInfo) => {
  await page.goto(app + '/#settings')
  await expect(page.getByRole('button', { name: 'llama.cpp', exact: true })).toHaveCount(0)
  await page.getByRole('button', { name: 'ComfyUI', exact: true }).click()
  await expect(page.locator('#comfyui')).toBeVisible()
  const card = page.locator('#comfyui')
  await card.getByLabel('Address').fill('http://127.0.0.1:8188')
  await card.getByLabel('Address').blur()
  // the file is written by this save: there is none before
  const file = testInfo.outputPath('backend', 'config.toml')
  const config = () => (existsSync(file) ? readFileSync(file, 'utf8') : '')
  await expect.poll(config).toContain('comfyui = "http://127.0.0.1:8188"')
})

test('handing over, a chat waits while ComfyUI has work, and says so', async ({
  page,
  appWithLlama,
}) => {
  const comfy = await fakeComfy()
  try {
    await handOverTo(page, appWithLlama, comfy.url)
    await chooseModel(appWithLlama, 'gemma-4-26b-a4b')
    await page.goto(appWithLlama)
    await send(page, 'hello')
    await expect(lastReply(page).locator('.status-line')).toHaveText(
      'Waiting for ComfyUI to finish its images',
    )
    await expect(page.locator('.pill')).toContainText('Waiting for ComfyUI')
    expect(comfy.frees).toBe(0)

    comfy.busy = false
    await expect(answerOf(lastReply(page))).toHaveText('Hello from llama')
    // ComfyUI's models left the card before the chat's loaded
    expect(comfy.frees).toBe(1)
  } finally {
    comfy.close()
  }
})
