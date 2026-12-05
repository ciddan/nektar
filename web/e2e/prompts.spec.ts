import { readFile } from 'node:fs/promises'
import type { Page } from '@playwright/test'
import { expect, test } from './fixtures'
import {
  TEXT_MODEL,
  chooseModel,
  lastReply,
  openConversation,
  seedConversations,
  send,
} from './helpers'

const rail = (page: Page) => page.getByRole('navigation', { name: 'Sections' })
const picker = (page: Page) => page.getByRole('button', { name: /^System prompt: / })

async function addPrompt(page: Page, name: string, text: string) {
  await page.getByRole('button', { name: 'New prompt' }).click()
  await page.getByRole('textbox', { name: 'Name' }).fill(name)
  await page.getByRole('textbox', { name: 'System prompt' }).fill(text)
}

async function pick(page: Page, name: string) {
  await picker(page).click()
  await page.locator('.menu.open').getByRole('button', { name }).click()
}

async function chat(page: Page, text: string) {
  await send(page, text)
  await expect(lastReply(page).locator('.msg-stats')).toBeVisible()
}

test('the new-chat selectors have room side by side and when stacked', async ({ page, app }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto(app)
  const model = page.getByRole('button', { name: 'Choose a model' })
  await expect(model).toBeVisible()
  const wideModel = (await model.boundingBox())!
  const widePrompt = (await picker(page).boundingBox())!
  expect(wideModel.y).toBe(widePrompt.y)
  expect(widePrompt.x - (wideModel.x + wideModel.width)).toBeGreaterThanOrEqual(12)

  await page.setViewportSize({ width: 400, height: 780 })
  const narrowModel = (await model.boundingBox())!
  const narrowPrompt = (await picker(page).boundingBox())!
  const stage = (await page.locator('.stage').boundingBox())!
  expect(narrowModel.x).toBe(narrowPrompt.x)
  expect(narrowModel.width).toBe(narrowPrompt.width)
  expect(narrowPrompt.y - (narrowModel.y + narrowModel.height)).toBeGreaterThanOrEqual(12)
  expect(narrowModel.x - stage.x).toBeGreaterThanOrEqual(16)
  expect(stage.x + stage.width - (narrowModel.x + narrowModel.width)).toBeGreaterThanOrEqual(16)
})

test('prompts are selected per conversation and their current text is sent and exported', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(page, TEXT_MODEL)
  await page.goto(app)
  await picker(page).click()
  await page.getByRole('link', { name: 'Manage prompts…' }).click()
  await addPrompt(page, 'Haiku', 'Answer in haiku.')
  await addPrompt(page, 'Plain', 'Keep it brief.')

  await rail(page).getByRole('button', { name: 'Chat' }).click()
  await pick(page, 'Haiku')
  await chat(page, 'First chat')
  expect(flm.last.messages[0]).toEqual({ role: 'system', content: 'Answer in haiku.' })

  await page.getByTitle('Conversations').click()
  await page.getByRole('button', { name: 'New chat' }).click()
  await page.getByTitle('Conversations').click()
  await expect(picker(page)).toHaveText('Haiku')
  await pick(page, 'Plain')
  await chat(page, 'Second chat')
  expect(flm.last.messages[0]).toEqual({ role: 'system', content: 'Keep it brief.' })

  await page.reload()
  await openConversation(page, 'First chat')
  await expect(picker(page)).toHaveText('Haiku')
  await rail(page).getByRole('button', { name: 'Prompts' }).click()
  await page.getByRole('textbox', { name: 'System prompt' }).fill('Write a haiku in Swedish.')
  await rail(page).getByRole('button', { name: 'Chat' }).click()
  await chat(page, 'One more')
  expect(flm.last.messages[0]).toEqual({ role: 'system', content: 'Write a haiku in Swedish.' })

  await page.getByTitle('Export the conversation').click()
  const download = page.waitForEvent('download')
  await page.getByRole('button', { name: 'JSON (.json)' }).click()
  const exported = JSON.parse(await readFile(await (await download).path(), 'utf8'))
  expect(exported.systemPrompt).toEqual({ name: 'Haiku', text: 'Write a haiku in Swedish.' })

  await openConversation(page, 'Second chat')
  await expect(picker(page)).toHaveText('Plain')
  await pick(page, 'None')
  await chat(page, 'Without a prompt')
  expect(flm.last.messages.some((m) => m.role === 'system')).toBe(false)
  await page.reload()
  await openConversation(page, 'Second chat')
  await expect(picker(page)).toHaveText('No system prompt')
})

test('search, duplicate and delete prompts', async ({ page, app, flm }) => {
  await chooseModel(page, TEXT_MODEL)
  await page.goto(`${app}/#settings`)
  await page.getByRole('link', { name: 'Manage prompts…' }).click()
  await addPrompt(page, 'Plain', 'Keep it brief.')
  await page.getByRole('button', { name: 'Duplicate Plain', exact: true }).click()
  await expect(page.getByRole('textbox', { name: 'Name' })).toHaveValue('Plain (copy)')
  await expect(page.getByRole('textbox', { name: 'System prompt' })).toHaveValue('Keep it brief.')
  await page.getByRole('searchbox').fill('copy')
  await expect(page.getByRole('button', { name: 'Duplicate Plain', exact: true })).toBeHidden()

  await rail(page).getByRole('button', { name: 'Chat' }).click()
  await pick(page, 'Plain (copy)')
  await chat(page, 'hello')
  await rail(page).getByRole('button', { name: 'Prompts' }).click()
  await page.getByRole('button', { name: 'Delete Plain (copy)' }).click()
  await page.getByRole('dialog').getByRole('button', { name: 'Delete prompt' }).click()
  await rail(page).getByRole('button', { name: 'Chat' }).click()
  await expect(picker(page)).toHaveText('Prompt deleted')
  await chat(page, 'goodbye')
  expect(flm.last.messages.some((m) => m.role === 'system')).toBe(false)
})

test('legacy settings become one saved prompt shared with legacy conversations', async ({
  page,
  app,
  flm,
}) => {
  await page.addInitScript((model) => {
    if (!localStorage.getItem('nektar.settings'))
      localStorage.setItem('nektar.settings', JSON.stringify({ model, sys: 'Answer in haiku.' }))
  }, TEXT_MODEL)
  await seedConversations(page, [
    { id: 'legacy', title: 'Old chat', t: 1, messages: [{ role: 'user', content: 'Old message' }] },
  ])
  await page.goto(app)
  await expect(picker(page)).toHaveText('System prompt')
  await pick(page, 'None')
  await page.reload()
  await expect(picker(page)).toHaveText('No system prompt')
  await openConversation(page, 'Old chat')
  await expect(picker(page)).toHaveText('System prompt')
  await chat(page, 'hello again')
  expect(flm.last.messages[0]).toEqual({ role: 'system', content: 'Answer in haiku.' })

  await rail(page).getByRole('button', { name: 'Prompts' }).click()
  await expect(page.getByRole('textbox', { name: 'Name' })).toHaveValue('System prompt')
  await expect(page.getByRole('textbox', { name: 'System prompt' })).toHaveValue('Answer in haiku.')
  await expect(page.getByRole('button', { name: 'Duplicate System prompt' })).toHaveCount(1)
  const stored = await page.evaluate(() => JSON.parse(localStorage.getItem('nektar.settings')!))
  expect(stored).not.toHaveProperty('sys')
})
