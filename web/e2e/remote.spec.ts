// An OpenAI-compatible API elsewhere: set up in Settings, its models in the picker beside the
// ones here, and chats with them.
import { readFileSync } from 'node:fs'
import { FAKE_OPENAI_KEY } from './backend'
import { answerOf, lastReply, statsOf } from './chat'
import { expect, test } from './fixtures'
import { send } from './helpers'

test('a remote API set up in Settings answers in the chat', async ({
  page,
  app,
  flm,
  remoteApi,
}, testInfo) => {
  await page.goto(app + '#settings/remote-api')
  const card = page.locator('#remote-api')
  await expect(card.locator('.status')).toHaveText('Not set up')

  // its address alone: it wants a key
  await card.getByLabel('Address').fill(remoteApi)
  await card.getByLabel('Address').press('Tab')
  await expect(card.locator('.status')).toHaveText("127.0.0.1 doesn't answer")
  await expect(card.locator('.serve-problem')).toHaveText(
    '127.0.0.1 answered: Incorrect API key provided.',
  )

  const key = card.getByLabel('API key')
  await key.fill(FAKE_OPENAI_KEY)
  await key.press('Tab')
  await expect(card.locator('.status')).toHaveText('127.0.0.1 answers · 3 models')
  // the field never shows the saved key
  await expect(key).toHaveValue('')
  await expect(key).toHaveAttribute('placeholder', /^Saved/)
  await card.getByLabel('Name').fill('Far')
  await card.getByLabel('Name').press('Tab')
  await expect(card.locator('.status')).toHaveText('Far answers · 3 models')
  await expect(page.locator('.status', { hasText: 'Far answers' })).toHaveCount(2)

  // the key is kept beside the config file, not in it
  const backend = testInfo.outputPath('backend')
  expect(readFileSync(`${backend}/remote-api-key`, 'utf8').trim()).toBe(FAKE_OPENAI_KEY)
  expect(readFileSync(`${backend}/config.toml`, 'utf8')).not.toContain(FAKE_OPENAI_KEY)

  await page.goto(app)
  await page.getByRole('button', { name: 'Choose a model' }).click()
  const menu = page.locator('.menu.open')
  await expect(menu.locator('.menu__group')).toHaveText(['NPU · FastFlowLM', 'Far · remote'])
  await expect(menu.locator('.menu__item', { hasText: 'Vision Fake' })).toContainText(
    'reads images · context 200,000',
  )
  await expect(menu.locator('.menu__item', { hasText: 'Gpt-Fake' })).toContainText('context 32,768')
  await menu.locator('.menu__item', { hasText: 'Gpt-Fake' }).click()

  await send(page, 'hello')
  await expect(answerOf(lastReply(page))).toHaveText('Hello from far away')
  await expect(statsOf(lastReply(page))).toContainText('20 prompt tokens')
  expect(flm.requests).toHaveLength(0)
  // its context is the meter's
  await expect(page.getByRole('button', { name: /^Context in use/ })).toContainText('/ 32.8k')
})

test('a model that refuses the temperature answers without it', async ({
  page,
  app,
  remoteApi,
}) => {
  await page.goto(app + '#settings/remote-api')
  const card = page.locator('#remote-api')
  await card.getByLabel('Address').fill(remoteApi)
  await card.getByLabel('Address').press('Tab')
  await card.getByLabel('API key').fill(FAKE_OPENAI_KEY)
  await card.getByLabel('API key').press('Tab')
  await expect(card.locator('.status')).toHaveText('127.0.0.1 answers · 3 models')

  await page.goto(app)
  await page.getByRole('button', { name: 'Choose a model' }).click()
  await page.locator('.menu.open .menu__item', { hasText: 'Reasoner-Fake' }).click()
  await send(page, 'hello')
  await expect(answerOf(lastReply(page))).toHaveText('Hello from far away')
})
