import { readFile } from 'node:fs/promises'
import { expect, test } from './fixtures'
import { TEXT_MODEL, chooseModel, lastReply, send } from './helpers'

test('the Monitor shows the finished turn', async ({ page, app }) => {
  await chooseModel(page, TEXT_MODEL)
  await page.goto(app)
  await send(page, 'hello')
  await expect(lastReply(page).locator('.msg-stats')).toBeVisible()
  await page.locator('.rail').getByRole('button', { name: 'Monitor' }).click()

  const turns = page.locator('.card', { hasText: 'Recent turns' }).locator('tbody tr')
  await expect(turns).toHaveCount(1)
  await expect(turns.first()).toContainText('Qwen3:0.6b')
  await expect(page.locator('.metric', { hasText: 'Writing speed' })).toContainText('15.0')

  await page.getByRole('tab', { name: 'Profiling' }).click()
  // first token = model load + prompt reading, from FLM's usage
  await expect(page.locator('.tile', { hasText: 'First token after' })).toContainText('0.75 s')
  await expect(page.locator('.split__part').first()).toBeVisible()
})

test('a conversation exports as Markdown and JSON', async ({ page, app }) => {
  await chooseModel(page, TEXT_MODEL)
  await page.goto(app)
  await send(page, 'hello')
  await expect(lastReply(page).locator('.msg-stats')).toBeVisible()

  const files: Record<string, string> = {}
  for (const format of ['Markdown (.md)', 'JSON (.json)']) {
    await page.getByTitle('Export the conversation').click()
    const download = page.waitForEvent('download')
    await page.getByRole('button', { name: format }).click()
    const file = await download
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
