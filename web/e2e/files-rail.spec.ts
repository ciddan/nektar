import { expect, test } from './fixtures'
import { VISION_MODEL, chooseModel, png, send } from './helpers'
import { repliesSaved, settingsSaved } from './saved'

const imagePicker = "input[type=file][accept='image/*']"

test("the files rail shows a chat's pictures, large and in their message", async ({
  page,
  app,
}) => {
  await chooseModel(app, VISION_MODEL)
  await page.goto(app)
  await page.locator(imagePicker).setInputFiles([
    { name: 'orange.png', mimeType: 'image/png', buffer: png(64, 48) },
    { name: 'blue.png', mimeType: 'image/png', buffer: png(64, 48, [30, 90, 220]) },
  ])
  await expect(page.locator('.cchip img.thumb')).toHaveCount(2)
  await send(page, 'compare them')

  const button = page.getByRole('button', { name: 'Files in this chat: 2' })
  await expect(button).toHaveAttribute('aria-pressed', 'false')
  await button.click()
  const rail = page.getByRole('complementary', { name: 'Files in this chat' })
  await expect(rail.locator('.chat-files__head')).toHaveText(/^You · /)
  const tiles = rail.locator('.tile__open img')
  await expect(tiles).toHaveCount(2)

  // newest first by default: the order turns around
  const shownOrder = () =>
    tiles.evaluateAll((imgs) => imgs.map((img) => (img as HTMLImageElement).dataset.attachment))
  const newest = await shownOrder()
  await rail.getByRole('button', { name: 'Oldest first' }).click()
  expect(await shownOrder()).toEqual(newest.toReversed())

  // a picture opens large, with what it is, and goes to its message
  const lightbox = page.locator('dialog.lightbox')
  await tiles.first().click()
  await expect(lightbox.locator('.lightbox__about')).toContainText('1 / 2')
  await expect(lightbox.locator('.lightbox__caption')).toHaveText(/^Your picture · You · /)
  await lightbox.getByRole('button', { name: 'Go to message' }).click()
  await expect(lightbox).toHaveCount(0)

  // the rail and its order stay as they were left
  await repliesSaved(app, 'compare them')
  await settingsSaved(app, { filesRail: true, filesOrder: 'oldest' })
  await page.reload()
  await expect(rail.locator('.tile__open img')).toHaveCount(2)
  await expect(rail.getByRole('button', { name: 'Oldest first' })).toHaveAttribute(
    'aria-pressed',
    'true',
  )
  await page.getByRole('button', { name: 'Files in this chat: 2' }).click()
  await expect(rail).toHaveCount(0)
})

test("on a phone, a chat's files open in a sheet that a picture's Escape leaves open", async ({
  page,
  app,
}) => {
  await chooseModel(app, VISION_MODEL)
  await page.setViewportSize({ width: 375, height: 812 })
  await page.goto(app)
  await page
    .locator(imagePicker)
    .setInputFiles([{ name: 'orange.png', mimeType: 'image/png', buffer: png() }])
  await expect(page.locator('.cchip img.thumb')).toHaveCount(1)
  await send(page, 'what is it')

  await page.getByRole('button', { name: 'Files in this chat: 1' }).click()
  const sheet = page.getByRole('dialog', { name: 'Files in this chat' })
  await sheet.locator('.tile__open').click()
  const lightbox = page.locator('dialog.lightbox')
  await expect(lightbox).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(lightbox).toHaveCount(0)
  await expect(sheet).toBeVisible()

  await sheet.getByRole('button', { name: /^Go to the message with/ }).click()
  await expect(sheet).toHaveCount(0)
})
