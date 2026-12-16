// llama.cpp beside FastFlowLM: one picker for both runners' models, and chats with either.
import { expect, test } from './fixtures'
import { chooseModel, lastReply, send, TEXT_MODEL } from './helpers'

const LLAMA_MODEL = 'gemma-4-26b-a4b'

test('the picker lists each runner’s models under its own heading', async ({
  page,
  appWithLlama,
}) => {
  await page.goto(appWithLlama)
  await page.getByRole('button', { name: 'Choose a model' }).click()
  const menu = page.locator('.menu.open')
  await expect(menu.locator('.menu__group')).toHaveText(['NPU · FastFlowLM', 'llama.cpp'])
  const gemma = menu.locator('.menu__item', { hasText: 'Gemma-4-26b-a4b' })
  await expect(gemma).toContainText('reads images · context 8,192 · loads on first reply')
})

test('one runner’s models have no heading', async ({ page, app }) => {
  await page.goto(app)
  await page.getByRole('button', { name: 'Choose a model' }).click()
  await expect(page.locator('.menu.open .menu__item').first()).toBeVisible()
  await expect(page.locator('.menu.open .menu__group')).toHaveCount(0)
})

test('a llama.cpp model answers, with its speeds from llama.cpp’s timings', async ({
  page,
  appWithLlama,
}) => {
  await chooseModel(appWithLlama, LLAMA_MODEL)
  await page.goto(appWithLlama)
  await send(page, 'hello')
  await expect(lastReply(page).locator('.md')).toHaveText('Hello from llama')
  const stats = lastReply(page).locator('.msg-stats')
  await expect(stats).toContainText('48.0 pp/s')
  await expect(stats).toContainText('15.0 tok/s')
  await expect(stats).toContainText('42 prompt tokens (30 cached)')
})

test('switching runners mid-conversation goes to the other runner', async ({
  page,
  appWithLlama,
  flm,
}) => {
  await chooseModel(appWithLlama, LLAMA_MODEL)
  await page.goto(appWithLlama)
  await send(page, 'first')
  await expect(lastReply(page).locator('.md')).toHaveText('Hello from llama')
  expect(flm.requests).toHaveLength(0)

  // the chip says the model's family and size, marked as llama.cpp's
  const chip = page.getByRole('button', { name: 'Model: Gemma-4-26b-a4b' })
  await expect(chip).toHaveText('Gemma 4 26B')
  await expect(chip).toHaveAttribute('data-runner', 'llama.cpp')
  await expect(chip).toHaveAttribute('title', 'Gemma-4-26b-A4b, on llama.cpp')
  await chip.click()
  await page.locator('.menu.open .menu__item', { hasText: 'Qwen3:0.6b' }).click()
  // and then FastFlowLM's
  await expect(page.getByRole('button', { name: 'Model: Qwen3:0.6b' })).toHaveAttribute(
    'data-runner',
    'flm',
  )
  await send(page, 'second')
  await expect(lastReply(page).locator('.md')).toHaveText('Hello there!')
  expect(flm.requests.at(-1)?.model).toBe(TEXT_MODEL)
})

test.describe('a model that takes a while to load', () => {
  test.use({ llamaLoadTime: 2 })

  test('the page says it is loading, then reading the prompt', async ({ page, appWithLlama }) => {
    await chooseModel(appWithLlama, LLAMA_MODEL)
    await page.goto(appWithLlama)
    await send(page, 'hello')
    await expect(page.locator('.pill')).toHaveText('Loading the model')
    await expect(lastReply(page).locator('.status-line')).toHaveText('Loading the model')
    await expect(lastReply(page).locator('.md')).toHaveText('Hello from llama')
    await expect(lastReply(page).locator('.msg-stats')).toContainText(/model loaded in \d\.\d s/)
    await expect(page.locator('.pill')).toHaveText('Ready')
  })
})

test('a model that fails to load says so in the reply', async ({ page, appWithLlama }) => {
  await chooseModel(appWithLlama, 'broken')
  await page.goto(appWithLlama)
  await send(page, 'hello')
  await expect(lastReply(page).locator('.notice')).toContainText(
    "llama-server couldn't load broken (exit code 1). Nektar didn't start this llama-server, so its log is wherever it runs.",
  )
  await expect(page.locator('.pill')).toHaveText('Error')
})
