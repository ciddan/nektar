import { readFile } from 'node:fs/promises'
import type { Page } from '@playwright/test'
import { chatNamed, currentChat, lastReply, questionsIn, statsOf, stepResults } from './chat'
import { expect, test } from './fixtures'
import {
  TEXT_MODEL,
  chooseModelAlone,
  png,
  savedConversations,
  savedMessages,
  send,
  storeRequest,
} from './helpers'

const picture = 'data:image/png;base64,' + png().toString('base64')

/** An export as export.ts writes it, with one document from before documents kept their text. */
const exported = {
  title: 'Imported haiku',
  model: TEXT_MODEL,
  systemPrompt: { name: 'Haiku', text: 'Write a haiku in Swedish.' },
  exported: '2026-11-02T10:00:00.000Z',
  messages: [
    {
      role: 'user',
      content: 'Read these, and this picture',
      documents: [{ name: 'notes.txt', text: 'Bees make honey.' }, 'old.pdf'],
      images: [picture],
    },
    {
      role: 'assistant',
      content: 'Honey, said the bees [1].',
      reasoning: 'A short reply.',
      steps: [
        { kind: 'search', q: 'bees honey', url: '', state: 'ok', results: [1] },
        {
          kind: 'run',
          language: 'python',
          code: 'print(7 * 6)',
          state: 'ok',
          exit: 0,
          timedOut: false,
          stdout: '42\n',
          stderr: '',
          files: [],
          notes: [],
        },
      ],
      sources: [{ url: 'https://example.com/bees', title: 'Bees' }],
      skills: [{ name: 'Haiku', text: 'Write in 5-7-5.', chosen: true }],
    },
  ],
}

const importPicker = (page: Page) =>
  page.getByRole('complementary', { name: 'Conversations' }).locator('input[type=file]')

async function importFile(page: Page, name: string, body: string) {
  await page.getByTitle('Conversations').click()
  await importPicker(page).setInputFiles({
    name,
    mimeType: 'application/json',
    buffer: Buffer.from(body),
  })
}

test('an exported conversation imports as a new one, and goes on', async ({ page, app, flm }) => {
  await chooseModelAlone(app, TEXT_MODEL)
  await page.goto(app)
  await importFile(page, 'imported-haiku.json', JSON.stringify(exported))

  await expect(currentChat(page)).toContainText('Imported haiku')
  await page.getByTitle('Conversations').click()
  await expect(lastReply(page)).toContainText('Honey, said the bees')
  // its steps, as they were
  await expect(lastReply(page).locator('.wstep:not(.used-skill) b')).toHaveText('bees honey')
  await expect(stepResults(lastReply(page).locator('details.run'))).toHaveText('exit 0')
  await expect(lastReply(page).locator('.used-skill')).toContainText('Haiku')
  const shown = questionsIn(page).locator('.msgimg img')
  await expect.poll(() => shown.evaluate((img: HTMLImageElement) => img.naturalWidth)).toBe(4)
  await expect(page.getByRole('button', { name: /^System prompt: / })).toHaveText('Haiku')

  // saved whole: the picture in the store, the documents with their text
  await expect.poll(async () => (await savedMessages(app, 'Imported haiku')).length).toBe(2)
  const [first] = (await savedMessages(app, 'Imported haiku')) as {
    images: string[]
    docs: { name: string; text: string }[]
  }[]
  expect(first!.images).toHaveLength(1)
  expect(first!.docs.map((d) => d.name)).toEqual(['notes.txt', 'old.pdf'])
  const prompts = (await (await storeRequest(app, '/prompts')).json()) as { name: string }[]
  expect(prompts.map((p) => p.name)).toEqual(['Haiku'])

  await send(page, 'One more')
  await expect(statsOf(lastReply(page))).toBeVisible()
  expect(flm.last.messages[0]).toEqual({ role: 'system', content: 'Write a haiku in Swedish.' })
  expect(JSON.stringify(flm.last.messages[1])).toContain('Bees make honey.')
  // the skill it loaded, the search it made and the code it ran, sent again before the reply
  const calls = flm.last.messages.flatMap((m) => m.tool_calls ?? []).map((c) => c.function.name)
  expect(calls).toEqual(['use_skill', 'search', 'run'])

  // exported again, it says what was imported
  await page.getByTitle('Export the conversation').click()
  const download = page.waitForEvent('download')
  await page.getByRole('button', { name: 'JSON (.json)' }).click()
  const again = JSON.parse(await readFile(await (await download).path(), 'utf8'))
  expect(again.systemPrompt).toEqual(exported.systemPrompt)
  expect(again.messages[0].images).toEqual([picture])
  expect(again.messages[0].documents[0]).toEqual({ name: 'notes.txt', text: 'Bees make honey.' })
  expect(again.messages[1]).toEqual(exported.messages[1])

  // a second import of it keeps the prompt there is, rather than adding another
  await importFile(page, 'again.json', JSON.stringify(again))
  await expect(chatNamed(page, 'Imported haiku')).toHaveCount(2)
  const after = (await (await storeRequest(app, '/prompts')).json()) as object[]
  expect(after).toHaveLength(1)
})

test('a file that is not an export says so', async ({ page, app }) => {
  await page.goto(app)
  await importFile(page, 'broken.json', '{"title":')
  await expect(page.getByRole('alert')).toHaveText('The file isn’t JSON.')
  await importPicker(page).setInputFiles({
    name: 'empty.json',
    mimeType: 'application/json',
    buffer: Buffer.from('{"title":"Nothing","messages":[]}'),
  })
  await expect(page.getByRole('alert')).toHaveText('The file has no messages to import.')
  expect(await savedConversations(app)).toEqual([])
})
