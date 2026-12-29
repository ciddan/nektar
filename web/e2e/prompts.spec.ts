import { readFile } from 'node:fs/promises'
import type { Page } from '@playwright/test'
import { lastReply, statsOf } from './chat'
import { expect, test } from './fixtures'
import {
  TEXT_MODEL,
  chooseModel,
  chooseModelAlone,
  openConversation,
  savedConversations,
  savedMessages,
  seedConversations,
  storeRequest,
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
  await expect(statsOf(lastReply(page))).toBeVisible()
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
  // at a phone's width the rail leaves the page, which slides over to the edge
  await expect.poll(async () => (await page.locator('main.main').boundingBox())!.x).toBe(0)
  // measured at once: just resized, the page may still lay itself out between two measurements
  const [narrowModel, narrowPrompt, stage] = await model.evaluate(
    (model, prompt) => {
      const box = (element: Element) => {
        const { x, y, width, height } = element.getBoundingClientRect()
        return { x, y, width, height }
      }
      return [box(model), box(prompt!), box(model.closest('.stage')!)] as const
    },
    await picker(page).elementHandle(),
  )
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
  await chooseModelAlone(app, TEXT_MODEL)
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

  await expect.poll(async () => (await savedMessages(app, 'Second chat')).length).toBe(2)
  await expect
    .poll(async () => {
      const response = await storeRequest(app, '/prompts')
      return (await response.json()).map((p: { name: string }) => p.name)
    })
    .toEqual(expect.arrayContaining(['Haiku', 'Plain']))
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
  await expect.poll(async () => (await savedMessages(app, 'Second chat')).length).toBe(4)
  await expect
    .poll(async () => (await savedConversations(app)).find((c) => c.title === 'Second chat'))
    .toMatchObject({ promptId: null })
  await page.reload()
  await openConversation(page, 'Second chat')
  await expect(picker(page)).toHaveText('No system prompt')
})

test('search, duplicate and delete prompts', async ({ page, app, flm }) => {
  await chooseModelAlone(app, TEXT_MODEL)
  await page.goto(`${app}/#settings/model`)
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

test('a saved prompt is loaded with its conversation and shared across pages', async ({
  page,
  app,
  flm,
}) => {
  await chooseModelAlone(app, TEXT_MODEL)
  await storeRequest(app, '/prompts/haiku', 'PUT', {
    name: 'Haiku',
    text: 'Answer in haiku.',
    updated: 1,
  })
  await seedConversations(app, [
    {
      id: 'existing',
      title: 'Saved chat',
      created: 1,
      promptId: 'haiku',
      messages: [{ role: 'user', content: 'Earlier message' }],
    },
  ])
  await page.goto(app)
  await expect(picker(page)).toHaveText('No system prompt')
  await openConversation(page, 'Saved chat')
  await expect(picker(page)).toHaveText('Haiku')
  await chat(page, 'hello again')
  expect(flm.last.messages[0]).toEqual({ role: 'system', content: 'Answer in haiku.' })
})

test('a prompt that asks for them has suggested replies shown under the latest reply', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(`${app}/#settings/model`)
  await page.getByRole('link', { name: 'Manage prompts…' }).click()
  await addPrompt(page, 'Helpful', 'Be helpful.')
  const steering = page.getByRole('textbox', { name: /What the suggestions should be/ })
  await expect(steering).toBeHidden()
  await page.getByRole('checkbox', { name: /Suggest replies/ }).check()
  await expect(steering).toHaveAttribute('placeholder', /^Suggest 3 to 5 short messages/)
  await steering.fill('Offer two.')
  await expect
    .poll(async () => (await (await storeRequest(app, '/prompts')).json())[0])
    .toMatchObject({ suggest: true, suggestPrompt: 'Offer two.' })

  flm.suggestions = ['1. Tell me more', '2. Show an example']
  await rail(page).getByRole('button', { name: 'Chat' }).click()
  await pick(page, 'Helpful')
  await chat(page, 'Hi')
  const suggested = page.getByRole('group', { name: 'Suggested replies' })
  await expect(suggested.getByRole('button')).toHaveText(['Tell me more', 'Show an example'])
  const ask = flm.suggestRequests[0].messages.at(-1)!.content as string
  expect(ask.startsWith('Offer two.\n\n')).toBe(true)

  // kept with the reply
  await expect
    .poll(() => savedMessages(app, 'Hi'))
    .toContainEqual(expect.objectContaining({ suggestions: ['Tell me more', 'Show an example'] }))
  await page.reload()
  await openConversation(page, 'Hi')
  await expect(suggested.getByRole('button')).toHaveCount(2)

  // one chosen goes in the message box, after what is written there
  const box = page.getByPlaceholder('Write a message...')
  await box.fill('Please:')
  await suggested.getByRole('button', { name: 'Show an example' }).click()
  await expect(box).toHaveValue('Please:\nShow an example')
  await expect(box).toBeFocused()

  // only the latest reply has them
  flm.suggestions = ['Thanks']
  await page.keyboard.press('Enter')
  await expect(statsOf(lastReply(page))).toHaveCount(1)
  await expect(suggested.getByRole('button')).toHaveText(['Thanks'])
  await expect(page.locator('.suggestions')).toHaveCount(1)
})

test('slots go in where the caret is, and are filled in when the prompt is sent', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(`${app}/#settings/model`)
  await page.getByRole('link', { name: 'Manage prompts…' }).click()
  await addPrompt(page, 'Dated', 'Today is . Model: ')
  const text = page.getByRole('textbox', { name: 'System prompt' })
  const slots = page.getByRole('group', { name: 'Slots' })
  await text.focus()
  await text.press('End')
  await slots.getByRole('button', { name: '{{model}}' }).click()
  await expect(text).toBeFocused()
  // the caret before the full stop
  for (let k = 0; k < '. Model: {{model}}'.length; k++) await text.press('ArrowLeft')
  await slots.getByRole('button', { name: '{{current_date}}' }).click()
  await expect(text).toHaveValue('Today is {{current_date}}. Model: {{model}}')
  await expect(slots.getByRole('button', { name: '{{timezone}}' })).toHaveAttribute(
    'title',
    /time zone/,
  )

  // a name that isn't a slot goes as written, as the editor says
  await text.press('End')
  await text.pressSequentially(' {{user}}')
  await expect(page.getByRole('status').filter({ hasText: 'sent as written' })).toHaveText(
    "{{user}} isn't a slot, so it's sent as written.",
  )

  await rail(page).getByRole('button', { name: 'Chat' }).click()
  await pick(page, 'Dated')
  await chat(page, 'What day is it?')
  const system = flm.last.messages[0].content as string
  expect(system).toMatch(
    new RegExp(`^Today is \\w+day, \\w+ \\d{1,2}, \\d{4}\\. Model: ${TEXT_MODEL} \\{\\{user\\}\\}`),
  )
})
