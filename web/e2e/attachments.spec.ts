import { strToU8, zipSync } from 'fflate'
import { answerOf, lastReply, questionsIn, statsOf } from './chat'
import { expect, test } from './fixtures'
import {
  TEXT_MODEL,
  VISION_MODEL,
  chooseModel,
  comfyPng,
  docx,
  openConversation,
  pdf,
  png,
  savedMessages,
  send,
  storeRequest,
} from './helpers'

// any file while Running code is on, as it is by default; documents only while it's off
const documentPicker = "input[type=file][multiple]:not([accept='image/*'])"
const imagePicker = "input[type=file][accept='image/*']"

/** WordprocessingML: a paragraph, and a table cell holding one */
const paragraph = (text: string) => `<w:p><w:r><w:t>${text}</w:t></w:r></w:p>`
const cell = (text: string) => `<w:tc>${paragraph(text)}</w:tc>`

test('a document goes with the message', async ({ page, app, flm }) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  await page.locator(documentPicker).setInputFiles({
    name: 'notes.md',
    mimeType: 'text/markdown',
    buffer: Buffer.from('# Notes\n\nThe NPU is fast.\n'),
  })
  await expect(page.locator('.cchip', { hasText: 'notes.md' })).toContainText('tokens') // read
  await page.getByTitle('Send').click()

  await expect(page.locator('.msgdoc')).toContainText('notes.md')
  await expect.poll(() => flm.requests.length).toBe(1)
  const text = flm.last.messages.at(-1)?.content
  expect(text).toMatch(/^Attached document "notes.md":\n\n# Notes\n\nThe NPU is fast\./)
  expect(text).toMatch(/Read the document and tell me what it is about\.$/)
})

test('with Running code off, an unreadable document is refused with a reason', async ({
  page,
  app,
}) => {
  await storeRequest(app, '/settings', 'PUT', { model: TEXT_MODEL, advancedTools: false })
  await page.goto(app)
  await page.locator(documentPicker).setInputFiles({
    name: 'old.doc',
    mimeType: 'application/msword',
    buffer: Buffer.from([0xd0, 0xcf, 0x11, 0xe0]),
  })
  await expect(page.locator('.hint')).toContainText('save it as .docx or PDF')
  await expect(page.locator('.hint')).toContainText(
    'With Running code on in Settings, code could open it.',
  )
  await expect(page.locator('.cchip', { hasText: 'old.doc' })).toHaveCount(0, { timeout: 8000 })
})

test('a PDF goes as its text, and a page without text as a picture', async ({ page, app, flm }) => {
  await chooseModel(app, VISION_MODEL)
  await page.goto(app)
  await page.locator(documentPicker).setInputFiles({
    name: 'report.pdf',
    mimeType: 'application/pdf',
    buffer: pdf(['The NPU reads this page aloud.', '']),
  })
  const chip = page.locator('.cchip', { hasText: 'report.pdf' })
  await expect(chip).toContainText('2 pages')
  await expect(chip).toContainText('1 scan')
  await send(page, 'Summarize it.')

  await expect.poll(() => flm.requests.length).toBe(1)
  const parts = flm.last.messages.at(-1)?.content
  expect(parts).toEqual([
    {
      type: 'text',
      // each picture labelled, with its size, for the model to hand one to a workflow
      text: expect.stringMatching(
        /^Attached document "report\.pdf" \(2 pages\):\n\n\[Page 1\]\nThe NPU reads this page aloud\.\n\n\[Page 2: a scan, attached as image no\. 1\]\n\n---\n\nSummarize it\.\n\n\(Attached: picture [0-9a-f]{6} \(\d+×\d+\)\.\)$/,
      ),
    },
    { type: 'image_url', image_url: { url: expect.stringMatching(/^data:image\/jpeg;base64,/) } },
  ])
})

test('a Word document goes as its paragraphs, a table row on a line', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  await page.locator(documentPicker).setInputFiles({
    name: 'plan.docx',
    mimeType: 'application/vnd.openxmlformats-officedocument.wordprocessingml.document',
    buffer: docx(
      paragraph('The plan') +
        `<w:tbl><w:tr>${cell('Step')}${cell('Owner')}</w:tr></w:tbl>` +
        '<w:p><w:r><w:t>One</w:t><w:tab/><w:t>two</w:t><w:br/><w:t>three</w:t></w:r></w:p>',
    ),
  })
  await expect(page.locator('.cchip', { hasText: 'plan.docx' })).toContainText('tokens')
  await send(page, 'What is it?')
  await expect.poll(() => flm.requests.length).toBe(1)
  expect(flm.last.messages.at(-1)?.content).toBe(
    'Attached document "plan.docx":\n\nThe plan\nStep | Owner\nOne\ttwo\nthree\n\n---\n\nWhat is it?',
  )
})

test('a document with a DTD is refused', async ({ page, app }) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  const xml =
    '<?xml version="1.0"?><!DOCTYPE d [<!ENTITY a "aaaa">]>' +
    '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"/>'
  await page.locator(documentPicker).setInputFiles({
    name: 'bomb.docx',
    mimeType: 'application/vnd.openxmlformats-officedocument.wordprocessingml.document',
    buffer: Buffer.from(zipSync({ 'word/document.xml': strToU8(xml) })),
  })
  await expect(page.locator('.hint')).toContainText('a DTD in its XML')
})

test('a picture reaches the model and survives a reload', async ({ page, app, flm }) => {
  await chooseModel(app, VISION_MODEL)
  await page.goto(app)
  await page.locator(imagePicker).setInputFiles({
    name: 'dot.png',
    mimeType: 'image/png',
    buffer: png(),
  })
  await expect(page.locator('.cchip img.thumb')).toHaveCount(1)
  await send(page, 'what colour?')
  await expect(questionsIn(page).locator('.msgimg img')).toHaveCount(1)

  await expect.poll(() => flm.requests.length).toBe(1)
  const parts = flm.last.messages.at(-1)?.content
  expect(parts).toEqual([
    {
      type: 'text',
      text: expect.stringMatching(/^what colour\?\n\n\(Attached: picture [0-9a-f]{6} \(4×4\)\.\)$/),
    },
    { type: 'image_url', image_url: { url: expect.stringMatching(/^data:image\/jpeg;base64,/) } },
  ])
  await expect(statsOf(lastReply(page))).toBeVisible()
  await expect.poll(async () => (await savedMessages(app, 'what colour?')).length).toBe(2)
  await page.reload()
  await openConversation(page, 'what colour?')
  const picture = questionsIn(page).locator('.msgimg img')
  await expect(picture).toBeVisible()
  await expect.poll(() => picture.evaluate((img: HTMLImageElement) => img.naturalWidth)).toBe(4)
})

/** a ComfyUI prompt and workflow, cut down */
const comfyPrompt = {
  '3': {
    inputs: { seed: 42, steps: 20, sampler_name: 'euler', positive: ['6', 0] },
    class_type: 'KSampler',
  },
  '6': { inputs: { text: 'a red fox in the snow' }, class_type: 'CLIPTextEncode' },
}
const comfyWorkflow = { nodes: [{ id: 3, type: 'KSampler', widgets_values: [42, 'fixed', 20] }] }

test('a picture from ComfyUI goes as a picture alone, not with its graph', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, VISION_MODEL)
  await page.goto(app)
  await page.locator(imagePicker).setInputFiles({
    name: 'fox.png',
    mimeType: 'image/png',
    buffer: comfyPng({ prompt: comfyPrompt, workflow: comfyWorkflow }),
  })
  await expect(page.locator('.cchip img.thumb')).toHaveCount(1)
  await expect(page.locator('.cchip')).toHaveCount(1)
  await send(page, 'What seed?')

  await expect.poll(() => flm.requests.length).toBe(1)
  expect(flm.last.messages.at(-1)?.content).toEqual([
    {
      type: 'text',
      text: expect.stringMatching(/^What seed\?\n\n\(Attached: picture [0-9a-f]{6} \(8×8\)\.\)$/),
    },
    { type: 'image_url', image_url: { url: expect.stringMatching(/^data:image\/jpeg;base64,/) } },
  ])
})

test("a message's pictures open large, one at a time", async ({ page, app }) => {
  await chooseModel(app, VISION_MODEL)
  await page.goto(app)
  await page.locator(imagePicker).setInputFiles([
    { name: 'orange.png', mimeType: 'image/png', buffer: png(64, 48) },
    { name: 'blue.png', mimeType: 'image/png', buffer: png(64, 48, [30, 90, 220]) },
  ])
  await expect(page.locator('.cchip img.thumb')).toHaveCount(2)
  await send(page, 'compare them')
  const pictures = questionsIn(page).locator('.msgimg')
  await expect(pictures).toHaveCount(2)
  const hashes = await pictures
    .locator('img')
    .evaluateAll((imgs) => imgs.map((img) => (img as HTMLImageElement).dataset.attachment))

  const lightbox = page.locator('dialog.lightbox')
  const shown = lightbox.locator('img')
  await pictures.nth(1).click()
  await expect(lightbox).toBeVisible()
  await expect(shown).toHaveAttribute('data-attachment', hashes[1]!)
  await expect.poll(() => shown.evaluate((img: HTMLImageElement) => img.naturalWidth)).toBe(64)
  await expect(lightbox.locator('.lightbox__count')).toHaveText('2 / 2')
  await page.keyboard.press('ArrowRight') // past the last, back to the first
  await expect(shown).toHaveAttribute('data-attachment', hashes[0]!)
  await lightbox.getByTitle('Previous picture').click()
  await expect(lightbox.locator('.lightbox__count')).toHaveText('2 / 2')
  await page.keyboard.press('Escape')
  await expect(lightbox).toHaveCount(0)

  // a click beside the picture closes it; a click on it doesn't
  await pictures.first().click()
  await shown.click()
  await expect(lightbox).toBeVisible()
  await lightbox.click({ position: { x: 80, y: 80 } })
  await expect(lightbox).toHaveCount(0)
})

test('on a phone, a swipe goes through the pictures shown large', async ({ page, app }) => {
  await chooseModel(app, VISION_MODEL)
  await page.setViewportSize({ width: 375, height: 812 })
  await page.goto(app)
  await page.locator(imagePicker).setInputFiles([
    { name: 'orange.png', mimeType: 'image/png', buffer: png(64, 48) },
    { name: 'blue.png', mimeType: 'image/png', buffer: png(64, 48, [30, 90, 220]) },
    { name: 'green.png', mimeType: 'image/png', buffer: png(64, 48, [40, 200, 90]) },
  ])
  await expect(page.locator('.cchip img.thumb')).toHaveCount(3)
  await send(page, 'compare them')
  const pictures = questionsIn(page).locator('.msgimg')
  await expect(pictures).toHaveCount(3)
  const hashes = await pictures
    .locator('img')
    .evaluateAll((imgs) => imgs.map((img) => (img as HTMLImageElement).dataset.attachment))

  await pictures.first().click()
  const lightbox = page.locator('dialog.lightbox')
  const shown = lightbox.locator('img')
  await expect(shown).toHaveAttribute('data-attachment', hashes[0]!)
  const finger = { pointerType: 'touch', isPrimary: true, pointerId: 1, clientY: 400 }
  const swipe = async (from: number, to: number, y = 400) => {
    await shown.dispatchEvent('pointerdown', { ...finger, clientX: from })
    await shown.dispatchEvent('pointermove', { ...finger, clientX: (from + to) / 2, clientY: y })
    await shown.dispatchEvent('pointerup', { ...finger, clientX: to, clientY: y })
  }

  await swipe(300, 80) // to the left: the next
  await expect(shown).toHaveAttribute('data-attachment', hashes[1]!)
  await swipe(80, 300) // to the right: the one before
  await expect(shown).toHaveAttribute('data-attachment', hashes[0]!)
  await swipe(80, 300) // past the first, to the last
  await expect(shown).toHaveAttribute('data-attachment', hashes[2]!)
  // a short one, or one more down than across, goes nowhere
  await swipe(200, 170)
  await swipe(200, 130, 650)
  await expect(shown).toHaveAttribute('data-attachment', hashes[2]!)
  await expect(lightbox).toBeVisible()
})

test('a text-only model offers no image attach', async ({ page, app }) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  await page.getByTitle('Options').click()
  await expect(page.getByRole('button', { name: 'Attach a document' })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Attach an image' })).toHaveCount(0)
})

test('Escape that closes something leaves the reply going', async ({ page, app, flm }) => {
  await chooseModel(app, VISION_MODEL)
  await page.goto(app)
  await page
    .locator(imagePicker)
    .setInputFiles([{ name: 'orange.png', mimeType: 'image/png', buffer: png() }])
  await expect(page.locator('.cchip img.thumb')).toHaveCount(1)
  flm.hold()
  await send(page, 'a slow one')
  await expect(answerOf(lastReply(page))).toContainText('xxx')
  flm.trickle()

  const lightbox = page.locator('dialog.lightbox')
  await questionsIn(page).locator('.msgimg').click()
  await expect(lightbox).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(lightbox).toHaveCount(0)

  await page.getByTitle('Rename the conversation').click()
  await page.getByLabel('Conversation title').press('Escape')
  await expect(page.getByLabel('Conversation title')).toHaveCount(0)

  await page
    .getByRole('button', { name: /^System prompt/ })
    .first()
    .click()
  await page.keyboard.press('Escape')
  await expect(page.locator('.send')).toHaveAttribute('title', 'Stop')
  expect(flm.disconnects).toBe(0)

  // with nothing to close, it stops the reply
  await page.keyboard.press('Escape')
  await expect(lastReply(page)).toContainText('Stopped.')
})
