// "Running code" keeps the original of each file attached, beside what the model reads,
// and the message offers it to save again.
import { readFile } from 'node:fs/promises'
import { questionsIn } from './chat'
import { expect, test } from './fixtures'
import { VISION_MODEL, png, savedMessages, send, storeRequest } from './helpers'

test.use({ podman: true })

// any file while Running code is on, so no `accept` to find it by
const documentPicker = 'input[type=file]:not([accept])'
const imagePicker = "input[type=file][accept='image/*']"

const photo = png(64, 48)
const notes = Buffer.from('# Notes\n\nThe NPU is fast.\n')

test('the originals are kept through a reload, never sent, and saved from the message', async ({
  page,
  app,
  flm,
}) => {
  await storeRequest(app, '/settings', 'PUT', { model: VISION_MODEL, advancedTools: true })
  await page.goto(app)
  await page.locator(imagePicker).setInputFiles({
    name: 'photo.png',
    mimeType: 'image/png',
    buffer: photo,
  })
  await page.locator(documentPicker).setInputFiles({
    name: 'notes.md',
    mimeType: 'text/markdown',
    buffer: notes,
  })
  await expect(page.locator('.cchip img.thumb')).toHaveCount(1)
  await expect(page.locator('.cchip', { hasText: 'notes.md' })).toContainText('tokens')

  // the draft keeps them
  const keptInDraft = async () => {
    const draft = await storeRequest(app, '/drafts/new').then(
      (response) => response.json(),
      () => null,
    )
    return [draft?.images[0]?.original?.mime, draft?.docs[0]?.original?.mime]
  }
  await expect.poll(keptInDraft).toEqual(['image/png', 'text/markdown'])
  await page.reload()
  await expect(page.locator('.cchip img.thumb')).toHaveCount(1)
  await send(page, 'Look.')

  // named after the document
  await expect.poll(async () => (await savedMessages(app, 'notes.md')).length).toBe(2)
  const [question] = (await savedMessages(app, 'notes.md')) as { files?: object[] }[]
  expect(question?.files).toEqual([
    { name: 'photo.png', hash: expect.any(String), mime: 'image/png', size: photo.length },
    { name: 'notes.md', hash: expect.any(String), mime: 'text/markdown', size: notes.length },
  ])
  // the model reads the scaled picture and the text, as without them (the turn asks first
  // whether the sandbox is built)
  await expect.poll(() => flm.requests.length).toBe(1)
  const parts = flm.last.messages.at(-1)?.content
  expect(parts).toEqual([
    { type: 'text', text: expect.stringMatching(/^Attached document "notes\.md"/) },
    { type: 'image_url', image_url: { url: expect.stringMatching(/^data:image\/jpeg;base64,/) } },
  ])

  const saving = questionsIn(page).locator('.msgdoc--save')
  await expect(saving).toHaveText(['notes.md', 'photo.png'])
  for (const [name, bytes] of [
    ['photo.png', photo],
    ['notes.md', notes],
  ] as const) {
    const download = page.waitForEvent('download')
    await saving.filter({ hasText: name }).click()
    expect((await download).suggestedFilename()).toBe(name)
    // from the server, not a copy the page made
    expect((await download).url()).toContain(`${app}/store/attachments/`)
    expect(await readFile(await (await download).path())).toEqual(bytes)
  }

  // an export names them, without them
  await page.getByTitle('Export the conversation').click()
  const download = page.waitForEvent('download')
  await page.getByRole('button', { name: 'JSON (.json)' }).click()
  const exported = JSON.parse(await readFile(await (await download).path(), 'utf8'))
  expect(exported.messages[0].files).toEqual([
    { name: 'photo.png', mime: 'image/png', size: photo.length },
    { name: 'notes.md', mime: 'text/markdown', size: notes.length },
  ])
})

test('with Running code off, no original is kept', async ({ page, app }) => {
  await storeRequest(app, '/settings', 'PUT', { model: VISION_MODEL, advancedTools: false })
  const uploads: string[] = []
  page.on('request', (request) => uploads.push(new URL(request.url()).pathname))
  await page.goto(app)
  await page.locator(imagePicker).setInputFiles({
    name: 'photo.png',
    mimeType: 'image/png',
    buffer: photo,
  })
  await expect(page.locator('.cchip img.thumb')).toHaveCount(1)
  await send(page, 'Look.')

  await expect.poll(async () => (await savedMessages(app, 'Look.')).length).toBe(2)
  const [question] = (await savedMessages(app, 'Look.')) as { files?: object[] }[]
  expect(question).not.toHaveProperty('files')
  await expect(questionsIn(page).locator('.msgdoc--save')).toHaveCount(0)
  expect(uploads).not.toContain('/store/files')
})

test('the setting is on by default, switched off in Settings and kept', async ({ page, app }) => {
  await page.goto(app + '/#settings/advanced-tools')
  const toggle = page.getByRole('switch', { name: 'Turn off running code' })
  await expect(toggle).toBeChecked()
  await toggle.click()
  await expect(page.getByRole('switch', { name: 'Turn on running code' })).not.toBeChecked()
  await expect
    .poll(async () => (await (await storeRequest(app, '/settings')).json()).advancedTools)
    .toBe(false)
})
