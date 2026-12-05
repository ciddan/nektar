import { expect, test } from './fixtures'
import { TEXT_MODEL, VISION_MODEL, chooseModel, png, send } from './helpers'

const documentPicker = "input[type=file][accept*='.pdf']"
const imagePicker = "input[type=file][accept='image/*']"

test('a document goes with the message', async ({ page, app, flm }) => {
  await chooseModel(page, TEXT_MODEL)
  await page.goto(app)
  await page.locator(documentPicker).setInputFiles({
    name: 'notes.md',
    mimeType: 'text/markdown',
    buffer: Buffer.from('# Notes\n\nThe NPU is fast.\n'),
  })
  await expect(page.locator('.cchip', { hasText: 'notes.md' })).toContainText('tokens') // read
  await page.getByTitle('Send').click()

  await expect(page.locator('.msgdoc')).toContainText('notes.md')
  const text = flm.last.messages.at(-1)?.content
  expect(text).toMatch(/^Attached document "notes.md":\n\n# Notes\n\nThe NPU is fast\./)
  expect(text).toMatch(/Read the document and tell me what it is about\.$/)
})

test('an unreadable document is refused with a reason', async ({ page, app }) => {
  await chooseModel(page, TEXT_MODEL)
  await page.goto(app)
  await page.locator(documentPicker).setInputFiles({
    name: 'old.doc',
    mimeType: 'application/msword',
    buffer: Buffer.from([0xd0, 0xcf, 0x11, 0xe0]),
  })
  await expect(page.locator('.hint')).toContainText('save it as .docx or PDF')
  await expect(page.locator('.cchip', { hasText: 'old.doc' })).toHaveCount(0, { timeout: 8000 })
})

test('an image goes to a model that reads images', async ({ page, app, flm }) => {
  await chooseModel(page, VISION_MODEL)
  await page.goto(app)
  await page.locator(imagePicker).setInputFiles({
    name: 'dot.png',
    mimeType: 'image/png',
    buffer: png(),
  })
  await expect(page.locator('.cchip img.thumb')).toHaveCount(1)
  await send(page, 'what colour?')
  await expect(page.locator('.msg-user img.msgimg')).toHaveCount(1)

  const parts = flm.last.messages.at(-1)?.content
  expect(parts).toEqual([
    { type: 'text', text: 'what colour?' },
    { type: 'image_url', image_url: { url: expect.stringMatching(/^data:image\/jpeg;base64,/) } },
  ])
})

test('a text-only model offers no image attach', async ({ page, app }) => {
  await chooseModel(page, TEXT_MODEL)
  await page.goto(app)
  await page.getByTitle('Options').click()
  await expect(page.getByRole('button', { name: 'Attach a document' })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Attach an image' })).toHaveCount(0)
})
