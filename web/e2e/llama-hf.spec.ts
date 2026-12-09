// Downloading a llama.cpp model from Hugging Face (the stand-in, with unsloth/tiny-GGUF), with
// the stand-in router that Nektar starts beside the stand-in FLM.
import { existsSync } from 'node:fs'
import type { Page } from '@playwright/test'
import { expect, test } from './fixtures'

async function lookUp(page: Page, app: string, repo: string) {
  await page.goto(app + '/#models')
  await page.getByRole('button', { name: 'llama.cpp', exact: true }).click()
  await page.getByRole('button', { name: 'Add a model' }).click()
  const dialog = page.getByRole('dialog', { name: 'Add a llama.cpp model' })
  // Hugging Face is the dialog's first tab
  await dialog.getByLabel('Repository').fill(repo)
  await dialog.getByRole('button', { name: 'Look up' }).click()
  return dialog
}

test('a model is downloaded from Hugging Face, listed, and deleted when removed', async ({
  page,
  appStartingLlama,
}, testInfo) => {
  const dialog = await lookUp(page, appStartingLlama, 'https://huggingface.co/unsloth/tiny-GGUF')
  // the largest quantization that leaves room, and the only projector, picked in advance
  await expect(dialog.getByLabel('Quantization')).toHaveValue('Q8_0')
  await expect(dialog.getByLabel('Projector')).toHaveValue('mmproj-BF16.gguf')
  await expect(dialog.getByLabel('Draft model')).toHaveValue('')
  await expect(dialog.getByLabel('Name in the API')).toHaveValue('tiny-q8_0')
  // the id follows the quantization
  await dialog.getByLabel('Quantization').selectOption('Q4_K_M')
  await expect(dialog.getByLabel('Name in the API')).toHaveValue('tiny-q4_k_m')
  await dialog.getByLabel('Draft model').selectOption('MTP/mtp-tiny.gguf')
  await expect(dialog.getByRole('status')).toContainText('to download')
  await dialog.getByRole('button', { name: 'Download' }).click()
  await expect(dialog).toBeHidden()

  // the model's row, not the download's
  const row = page
    .locator('.llama .model-row')
    .filter({ has: page.locator('.mrow__name', { hasText: /^Tiny$/ }) })
  await expect(row).toContainText('Hugging Face · unsloth/tiny-GGUF')
  await expect(row).toContainText('Reads images')
  await expect(row.locator('.badge', { hasText: /^Draft$/ })).toBeVisible()
  await expect(page.getByRole('progressbar')).toHaveCount(0)
  // Nektar started the router again with the new presets, so it can be used now
  await expect(row.getByRole('button', { name: 'Use Tiny' })).toBeVisible()

  const folder = testInfo.outputPath('backend', 'llama-store', 'tiny-q4_k_m')
  expect(existsSync(folder)).toBe(true)
  await row.getByRole('button', { name: 'Remove Tiny' }).click()
  const remove = page.getByRole('dialog', { name: 'Remove Tiny?' })
  await expect(remove).toContainText('Nektar deletes its downloaded files')
  await remove.getByRole('button', { name: 'Remove model' }).click()
  await expect(row).toBeHidden()
  expect(existsSync(folder)).toBe(false)
})

test('a repository Hugging Face doesn’t have is named in the dialog', async ({
  page,
  appWithLlama,
}) => {
  const dialog = await lookUp(page, appWithLlama, 'nobody/nothing-GGUF')
  await expect(dialog.getByRole('alert')).toContainText(
    'Hugging Face has no repository nobody/nothing-GGUF',
  )
  await expect(dialog.getByRole('button', { name: 'Download' })).toHaveCount(0)
})

test.describe('with a connection that breaks', () => {
  // each file's first transfer stops early, and Nektar tries again a second later. Files come at
  // 64 KiB a second, so what is left after the stop still takes long enough to watch.
  test.use({ hfBreakAfter: 1000, hfPace: 64 * 1024 })

  test('a download shows its progress, stops when asked, and goes on from where it stopped', async ({
    page,
    appWithLlama,
  }, testInfo) => {
    let dialog = await lookUp(page, appWithLlama, 'unsloth/tiny-GGUF')
    await dialog.getByRole('button', { name: 'Download' }).click()
    await expect(dialog).toBeHidden()

    const progress = page.getByRole('progressbar', { name: 'Downloading tiny-q8_0' })
    await expect(progress).toBeVisible()
    await expect(page.locator('.llama .model-row', { has: progress })).toContainText(
      'Hugging Face · unsloth/tiny-GGUF',
    )
    await page.getByRole('button', { name: 'Stop tiny-q8_0' }).click()
    await expect(
      page.getByRole('status').filter({ hasText: 'Download stopped · tiny-q8_0' }),
    ).toBeVisible()
    await expect(progress).toBeHidden()
    const partial = testInfo.outputPath('backend', 'llama-store', 'tiny-q8_0.partial')
    expect(existsSync(partial)).toBe(true)
    await expect(page.getByText('No llama.cpp models yet.')).toBeVisible()

    dialog = await lookUp(page, appWithLlama, 'unsloth/tiny-GGUF')
    await dialog.getByRole('button', { name: 'Download' }).click()
    await expect(progress).toBeVisible()
    await expect(page.locator('.llama .mrow__name', { hasText: /^Tiny$/ })).toBeVisible()
    await expect(progress).toBeHidden()
    expect(existsSync(partial)).toBe(false)
  })
})
