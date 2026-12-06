// The Models view's llama.cpp section: models registered from files on this computer, and
// forgotten again, with the stand-in router beside the stand-in FLM.
import { existsSync, mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { Page } from '@playwright/test'
import { expect, test } from './fixtures'

function u32(n: number) {
  const bytes = Buffer.alloc(4)
  bytes.writeUInt32LE(n)
  return bytes
}

function u64(n: number) {
  const bytes = Buffer.alloc(8)
  bytes.writeBigUInt64LE(BigInt(n))
  return bytes
}

/** A GGUF string: its length, then its bytes. */
function ggufText(text: string) {
  const bytes = Buffer.from(text)
  return [u64(bytes.length), bytes]
}

/** A GGUF file's start: a header with these string values and no tensors. */
function writeGguf(path: string, pairs: Record<string, string>) {
  const entries = Object.entries(pairs)
  const parts: Buffer[] = [Buffer.from('GGUF'), u32(3), u64(0), u64(entries.length)]
  for (const [key, value] of entries) parts.push(...ggufText(key), u32(8), ...ggufText(value))
  writeFileSync(path, Buffer.concat(parts))
}

/** A folder with a model the stand-in router lists, its projector, and one it doesn't. */
function ggufFolder(dir: string) {
  mkdirSync(dir, { recursive: true })
  writeGguf(join(dir, 'gemma-4-26B-A4B-it-Q4_K_M.gguf'), {
    'general.architecture': 'gemma4',
    'general.name': 'Gemma 4 26B A4B',
    'general.basename': 'gemma-4',
    'general.size_label': '26B-A4B',
  })
  writeGguf(join(dir, 'mmproj-gemma-4-BF16.gguf'), {
    'general.architecture': 'clip',
    'general.type': 'mmproj',
  })
  writeGguf(join(dir, 'Tiny-Coder.gguf'), { 'general.architecture': 'llama' })
  return dir
}

async function openLlamaSection(page: Page, app: string) {
  await page.goto(app + '/#models')
  await page.getByRole('button', { name: 'llama.cpp', exact: true }).click()
}

async function addFrom(page: Page, folder: string) {
  await page.getByRole('button', { name: 'Add a model' }).click()
  const dialog = page.getByRole('dialog', { name: 'Add a llama.cpp model' })
  await dialog.getByLabel('Folder').fill(folder)
  await dialog.getByRole('button', { name: 'Open' }).click()
  return dialog
}

test('a model from this computer is registered and listed, and the picker shows its name', async ({
  page,
  appWithLlama,
}, testInfo) => {
  const folder = ggufFolder(testInfo.outputPath('gguf'))
  await openLlamaSection(page, appWithLlama)
  await expect(page.getByText('No llama.cpp models yet.')).toBeVisible()

  const dialog = await addFrom(page, folder)
  // the folder's model and its only projector, picked in advance
  await expect(dialog.getByLabel('Model', { exact: true })).toHaveValue(
    join(folder, 'gemma-4-26B-A4B-it-Q4_K_M.gguf'),
  )
  await expect(dialog.getByLabel('Projector')).toHaveValue(join(folder, 'mmproj-gemma-4-BF16.gguf'))
  await expect(dialog.getByLabel('Name in the API')).toHaveValue('gemma-4-26b-a4b')
  await expect(dialog.getByLabel('Name shown')).toHaveValue('Gemma 4 26B A4B')
  await dialog.getByRole('button', { name: 'Add model' }).click()
  await expect(dialog).toBeHidden()

  const row = page.locator('.llama .model-row', { hasText: 'Gemma 4 26B A4B' })
  await expect(row).toContainText('Reads images')
  await expect(row).toContainText('Local files · ' + folder)
  // the stand-in router lists that id, so it can be used now
  await row.getByRole('button', { name: 'Use Gemma 4 26B A4B' }).click()
  // the new chat's picker names it as it was registered
  await expect(page.getByRole('button', { name: 'Gemma 4 26B A4B' })).toBeVisible()
})

test('a model the router doesn’t list yet says to restart it with the presets', async ({
  page,
  appWithLlama,
}, testInfo) => {
  const folder = ggufFolder(testInfo.outputPath('gguf'))
  await openLlamaSection(page, appWithLlama)
  const dialog = await addFrom(page, folder)
  await dialog.getByLabel('Model', { exact: true }).selectOption(join(folder, 'Tiny-Coder.gguf'))
  await expect(dialog.getByLabel('Name in the API')).toHaveValue('tiny-coder')
  await dialog.getByLabel('Projector').selectOption('')
  await dialog.getByRole('button', { name: 'Add model' }).click()

  const row = page.locator('.llama .model-row', { hasText: 'tiny-coder' })
  await expect(row).toContainText('Restart llama-server to use it')
  await expect(page.locator('.notice.restart')).toContainText('--models-preset')
  await expect(page.locator('.notice.restart')).toContainText('llama-models.ini')
})

test('a model is refused under a name FastFlowLM has', async ({ page, appWithLlama }, testInfo) => {
  const folder = ggufFolder(testInfo.outputPath('gguf'))
  await openLlamaSection(page, appWithLlama)
  const dialog = await addFrom(page, folder)
  await dialog.getByLabel('Name in the API').fill('qwen3:0.6b')
  await dialog.getByRole('button', { name: 'Add model' }).click()
  await expect(dialog.getByRole('alert')).toContainText('FastFlowLM has a model called qwen3:0.6b')
  await expect(dialog).toBeVisible()
})

test('removing a model forgets it and leaves its files', async ({
  page,
  appWithLlama,
}, testInfo) => {
  const folder = ggufFolder(testInfo.outputPath('gguf'))
  await openLlamaSection(page, appWithLlama)
  const dialog = await addFrom(page, folder)
  await dialog.getByRole('button', { name: 'Add model' }).click()
  const row = page.locator('.llama .model-row', { hasText: 'Gemma 4 26B A4B' })
  await row.getByRole('button', { name: 'Remove Gemma 4 26B A4B' }).click()

  const confirm = page.getByRole('dialog', { name: 'Remove Gemma 4 26B A4B?' })
  await expect(confirm).toContainText('Its files stay where they are, in ' + folder)
  await confirm.getByRole('button', { name: 'Remove model' }).click()
  await expect(row).toHaveCount(0)
  await expect(page.getByText('No llama.cpp models yet.')).toBeVisible()
  expect(existsSync(join(folder, 'gemma-4-26B-A4B-it-Q4_K_M.gguf'))).toBe(true)
})

test('without a llama-server, Models has no llama.cpp section', async ({ page, app }) => {
  await page.goto(app + '/#models')
  await expect(page.getByRole('heading', { name: 'Chat models' })).toBeVisible()
  await expect(page.getByRole('button', { name: 'llama.cpp', exact: true })).toHaveCount(0)
})
