import { readFile } from 'node:fs/promises'
import { expect, test } from './fixtures'
import {
  TEXT_MODEL,
  chooseModel,
  chooseModelAlone,
  lastReply,
  png,
  send,
  storeRequest,
} from './helpers'

test('the Monitor shows the finished turn', async ({ page, app }) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  await send(page, 'hello')
  await expect(lastReply(page).locator('.msg-stats')).toBeVisible()
  await page.locator('.rail').getByRole('button', { name: 'Monitor' }).click()

  const turns = page.locator('.card', { hasText: 'Recent turns' }).locator('tbody tr')
  await expect(turns).toHaveCount(1)
  await expect(turns.first()).toContainText('Qwen3:0.6b')
  await expect(turns.first()).toContainText('FastFlowLM')
  await expect(page.locator('.metric', { hasText: 'Writing speed' })).toContainText('15.0')
  await expect(page.locator('.metric', { hasText: 'Writing speed' })).toContainText(
    "FastFlowLM's decoding speed",
  )
  // the runner's own processes, and the GPU beside them
  await expect(page.locator('.model-in-use')).toContainText('FastFlowLM')
  await expect(page.locator('.livenum', { hasText: 'flm RAM' })).toBeVisible()
  const gpu = page.locator('.livenum', { hasText: 'GPU' })
  await expect(gpu).toContainText('37%')
  await expect(gpu).toContainText('12.0 GB of memory in use')
  await expect(page.locator('.metric', { hasText: 'Drafted' })).toHaveCount(0)

  await page.getByRole('tab', { name: 'Profiling' }).click()
  // first token = model load + prompt reading, from FLM's usage
  await expect(page.locator('.tile', { hasText: 'First token after' })).toContainText('0.75 s')
  await expect(page.locator('.split__part').first()).toBeVisible()
})

test('the context card says what filled the context, and auto-compaction can be turned off', async ({
  page,
  app,
}) => {
  await chooseModelAlone(app, TEXT_MODEL)
  await page.goto(app)
  await send(page, 'hello')
  await expect(lastReply(page).locator('.msg-stats')).toBeVisible()
  await page.locator('.rail').getByRole('button', { name: 'Monitor' }).click()

  const card = page.locator('.ctxcard')
  const row = (name: string) => card.locator('tr', { hasText: name })
  // the fake model counts 42 prompt tokens: with no system prompt and no tools, all the question
  await expect(row('Messages')).toContainText('42')
  await expect(row('System prompt')).toContainText('0')
  await expect(row('Tools')).toHaveClass(/is-none/)
  await expect(row('Reply')).toBeVisible()
  await expect(row('Free before compacting')).toBeVisible()
  await expect(row('Kept for replies')).toBeVisible()
  await expect(card.locator('.ctxbar__mark')).toBeVisible()

  // off in Settings: no compaction mark, and all the room is free space
  await page.locator('.rail').getByRole('button', { name: 'Settings' }).click()
  await page.getByRole('button', { name: 'Model', exact: true }).click()
  const auto = page.getByRole('group', { name: 'Auto-compaction' })
  await auto.getByRole('button', { name: 'Off' }).click()
  await expect
    .poll(
      async () =>
        ((await (await storeRequest(app, '/settings')).json()) as { autoCompact?: boolean })
          .autoCompact,
    )
    .toBe(false)
  await page.locator('.rail').getByRole('button', { name: 'Monitor' }).click()
  await expect(row('Free space')).toBeVisible()
  await expect(row('Kept for replies')).toHaveCount(0)
  await expect(card.locator('.ctxbar__mark')).toHaveCount(0)
})

test('a llama.cpp turn names its runner and how many drafted tokens it kept', async ({
  page,
  appWithLlama,
}) => {
  await chooseModelAlone(appWithLlama, 'gemma-4-26b-a4b')
  await page.goto(appWithLlama)
  await send(page, 'hello')
  await expect(lastReply(page).locator('.msg-stats')).toBeVisible()
  await page.locator('.rail').getByRole('button', { name: 'Monitor' }).click()

  await expect(page.locator('.model-in-use')).toContainText('llama.cpp')
  await expect(page.locator('.livenum', { hasText: 'llama-server CPU' })).toBeVisible()
  await expect(page.locator('.livenum', { hasText: 'llama-server RAM' })).toContainText(
    "its model's weights are in GPU memory",
  )
  // the stand-in read 12 tokens of the prompt, and had 30 in its cache
  await expect(page.locator('.metric', { hasText: 'Prompt reading' })).toContainText(
    '12 tokens in 0.25 s, 30 from the cache',
  )
  // the stand-in drafted 4 tokens and the model kept 3
  const drafted = page.locator('.metric', { hasText: 'Drafted' })
  await expect(drafted).toContainText('75% kept')
  await expect(drafted).toContainText('3 of 4 drafted tokens kept')
  const turns = page.locator('.card', { hasText: 'Recent turns' }).locator('tbody tr')
  await expect(turns.first()).toContainText('llama.cpp')
  // the model's tokenizer counted the parts (a token a word, in the stand-in): of the 42, the
  // question is 1, and the chat template the rest
  const context = page.locator('.ctxcard')
  await expect(context).toContainText('Counted by the model’s own tokenizer.')
  await expect(context.locator('tr', { hasText: 'Messages' })).toContainText('1')
  await expect(context.locator('tr', { hasText: 'Chat template' })).toContainText('41')

  await page.getByRole('tab', { name: 'Profiling' }).click()
  const table = page.locator('.card', { hasText: 'Recent turns by phase' })
  await expect(table.locator('th', { hasText: 'Drafted kept' })).toBeVisible()
  await expect(table.locator('tbody tr').first()).toContainText('llama.cpp')
  await expect(table.locator('tbody tr').first()).toContainText('3 of 4')
})

test('a llama.cpp turn tells its pictures from the chat template', async ({
  page,
  appWithLlama,
}) => {
  await chooseModelAlone(appWithLlama, 'gemma-4-26b-a4b')
  await page.goto(appWithLlama)
  await page.locator("input[type=file][accept='image/*']").setInputFiles({
    name: 'dot.png',
    mimeType: 'image/png',
    buffer: png(),
  })
  await expect(page.locator('.cchip img.thumb')).toHaveCount(1)
  await send(page, 'Describe')
  await expect(lastReply(page).locator('.msg-stats')).toBeVisible()
  await page.locator('.rail').getByRole('button', { name: 'Monitor' }).click()

  // of the stand-in's 42: the question is a word, and the picture's label and size 4 more;
  // counted again without the picture, 8 (its template puts 3 around the message); so the
  // template is 3, and the picture the other 34
  const context = page.locator('.ctxcard')
  await expect(context).toContainText('Counted by the model’s own tokenizer.')
  await expect(context.locator('tr', { hasText: 'Messages' })).toContainText('1')
  await expect(context.locator('tr', { hasText: 'Attached files' })).toContainText('34')
  await expect(context.locator('tr', { hasText: 'Chat template' })).toContainText('3')
  await expect(context.locator('tr', { hasText: 'Pictures and chat template' })).toHaveCount(0)
})

test('Settings names each runner that answers', async ({ page, appWithLlama }) => {
  await page.goto(appWithLlama + '/#settings')
  await expect(page.locator('.status', { hasText: 'flm serve answers' })).toBeVisible()
  await expect(page.locator('.status', { hasText: 'llama-server answers' })).toBeVisible()
})

test('an export the server cannot make says so', async ({ page, app }) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  await send(page, 'hello')
  await expect(lastReply(page).locator('.msg-stats')).toBeVisible()

  // binned from another page meanwhile
  const [conversation] = await (await storeRequest(app, '/conversations')).json()
  await storeRequest(app, `/conversations/${conversation.id}/bin`, 'POST', {})
  await page.getByTitle('Export the conversation').click()
  await page.getByRole('button', { name: 'Markdown (.md)' }).click()
  await expect(page.getByRole('alert')).toHaveText('Couldn’t export the conversation.')
})

test('a conversation exports as Markdown and JSON', async ({ page, app }) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  await send(page, 'hello')
  await expect(lastReply(page).locator('.msg-stats')).toBeVisible()

  const files: Record<string, string> = {}
  for (const format of ['Markdown (.md)', 'JSON (.json)']) {
    await page.getByTitle('Export the conversation').click()
    const download = page.waitForEvent('download')
    await page.getByRole('button', { name: format }).click()
    const file = await download
    expect(file.url()).toContain(`${app}/store/conversations/`)
    files[file.suggestedFilename()] = await readFile(await file.path(), 'utf8')
  }

  expect(Object.keys(files).toSorted()).toEqual(['hello.json', 'hello.md'])
  expect(files['hello.md']).toBe(
    '# hello\n\n**You**\n\nhello\n\n---\n\n**Nektar**\n\nHello there!\n',
  )
  expect(JSON.parse(files['hello.json']!)).toMatchObject({
    title: 'hello',
    model: TEXT_MODEL,
    messages: [
      { role: 'user', content: 'hello' },
      { role: 'assistant', content: 'Hello there!', reasoning: 'Let me think.' },
    ],
  })
})

test.describe('with an NVIDIA card', () => {
  test.use({ nvidiaMemory: 16 * 1024 ** 3 })

  test('the Monitor shows the card, not the GPU that draws the screen', async ({ page, app }) => {
    await page.goto(app + '/#monitor')
    // the stand-in NVML's card: 42% busy, 3 of its own 16 GB in use; the amdgpu one is 37%
    await expect(page.locator('.livenum', { hasText: 'GPU' })).toContainText('42%')
    await expect(page.getByText('3.0 of 16.0 GB of its own')).toBeVisible()
  })
})
