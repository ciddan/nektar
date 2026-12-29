import { questionsIn } from './chat'
import { expect, test } from './fixtures'
import { VISION_MODEL, chooseModel, png, send, storeRequest } from './helpers'
import { settingsSaved } from './saved'

/** Longer than the half second a finger must rest to select a file (long-press.ts). Nothing is to
 * happen meanwhile, so there is nothing to wait for but the time. */
const LONGER_THAN_A_PRESS = 700

const imagePicker = "input[type=file][accept='image/*']"

/** Waits until the server lists `count` files: the question that has them is saved, and the
 * Files page, which reads them from the server, has them too. */
async function filesSaved(app: string, count: number) {
  await expect
    .poll(async () => {
      const page = (await (await storeRequest(app, '/files')).json()) as { counts: { all: number } }
      return page.counts.all
    })
    .toBe(count)
}

test('the Files page lists the chats’ files and deletes them from the chat', async ({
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
  await expect(questionsIn(page).locator('.msgimg')).toHaveCount(2)
  const chat = page.url()
  await filesSaved(app, 2)

  await page.getByRole('button', { name: 'Files', exact: true }).click()
  const rows = page.locator('.file-row')
  await expect(rows).toHaveCount(2)
  await expect(page.getByRole('group', { name: 'Show' })).toContainText('Uploaded2')
  await page.getByRole('button', { name: /^Generated/ }).click()
  await expect(page.getByRole('heading', { name: 'Nothing generated yet' })).toBeVisible()
  await page.getByRole('button', { name: 'Show uploaded files' }).click()

  // one, from its row
  await rows.first().hover()
  await rows
    .first()
    .getByRole('button', { name: /^Delete / })
    .click()
  const dialog = page.locator('dialog.files-delete')
  await expect(dialog).toContainText('This can’t be undone.')
  await dialog.getByRole('button', { name: 'Delete file' }).click()
  await expect(rows).toHaveCount(1)

  // the other, selected
  await page.getByRole('button', { name: 'Select', exact: true }).click()
  await rows.first().getByRole('checkbox').check()
  const bar = page.getByRole('region', { name: 'Selected files' })
  await expect(bar).toContainText('1 selected')
  await bar.getByRole('button', { name: 'Delete 1 file' }).click()
  await dialog.getByRole('button', { name: 'Delete file' }).click()
  await expect(page.getByRole('heading', { name: 'No files yet' })).toBeVisible()

  // the chat shows where they were
  await page.goto(chat)
  await expect(questionsIn(page).locator('.msgimg')).toHaveCount(0)
  await expect(questionsIn(page).locator('.deleted-picture')).toHaveCount(2)
  await expect(page.getByRole('button', { name: 'Files in this chat: 0' })).toBeVisible()
})

test('on a phone, a long press on a file selects it', async ({ page, app }) => {
  await chooseModel(app, VISION_MODEL)
  await page.setViewportSize({ width: 375, height: 812 })
  await page.goto(app)
  await page.locator(imagePicker).setInputFiles([
    { name: 'orange.png', mimeType: 'image/png', buffer: png(64, 48) },
    { name: 'blue.png', mimeType: 'image/png', buffer: png(64, 48, [30, 90, 220]) },
  ])
  await expect(page.locator('.cchip img.thumb')).toHaveCount(2)
  await send(page, 'compare them')
  await expect(questionsIn(page).locator('.msgimg')).toHaveCount(2)
  await filesSaved(app, 2)
  await page.goto(app + '#files')
  const rows = page.locator('.file-row')
  await expect(rows).toHaveCount(2)

  const name = rows.first().locator('.file-row__name')
  const touch = { pointerType: 'touch', isPrimary: true, pointerId: 1, clientX: 60, clientY: 200 }
  // a short tap opens the picture, as a click does
  await name.dispatchEvent('pointerdown', touch)
  await name.dispatchEvent('pointerup', touch)
  await name.click()
  const lightbox = page.locator('dialog.lightbox')
  await expect(lightbox).toBeVisible()
  await page.keyboard.press('Escape')

  // a finger that moves is a scroll
  await name.dispatchEvent('pointerdown', touch)
  await name.dispatchEvent('pointermove', { ...touch, clientY: 240 })
  await page.waitForTimeout(LONGER_THAN_A_PRESS)
  await expect(rows.first().getByRole('checkbox')).toHaveCount(0)
  await name.dispatchEvent('pointerup', touch)

  // one that rests selects, and the click its lifting makes opens nothing
  await name.dispatchEvent('pointerdown', touch)
  await expect(rows.first().getByRole('checkbox')).toBeChecked()
  await name.dispatchEvent('pointerup', touch)
  await name.click()
  await expect(lightbox).toHaveCount(0)
  await expect(page.getByRole('region', { name: 'Selected files' })).toContainText('1 selected')

  // then a tap adds another
  await rows.nth(1).locator('.file-row__name').click()
  await expect(page.getByRole('region', { name: 'Selected files' })).toContainText('2 selected')
})

test('the Files page shows the files as a gallery, as the user left it', async ({ page, app }) => {
  await chooseModel(app, VISION_MODEL)
  await page.goto(app)
  await page.locator(imagePicker).setInputFiles([
    { name: 'wide.png', mimeType: 'image/png', buffer: png(80, 40) },
    { name: 'tall.png', mimeType: 'image/png', buffer: png(40, 80, [30, 90, 220]) },
  ])
  await expect(page.locator('.cchip img.thumb')).toHaveCount(2)
  await send(page, 'compare them')
  await expect(questionsIn(page).locator('.msgimg')).toHaveCount(2)
  await filesSaved(app, 2)

  await page.getByRole('button', { name: 'Files', exact: true }).click()
  await page.getByRole('button', { name: 'Gallery' }).click()
  const tiles = page.locator('.tile')
  await expect(tiles).toHaveCount(2)
  // each picture in its own shape, before it loads
  const shapes = await tiles.evaluateAll((all) =>
    all.map((tile) => Math.round((tile.clientHeight / tile.clientWidth) * 10) / 10),
  )
  expect(shapes.toSorted()).toEqual([0.5, 2])

  await page.getByRole('button', { name: 'Large tiles' }).click()
  await settingsSaved(app, { filesView: 'gallery', filesTile: 'large' })
  await page.reload()
  await expect(page.getByRole('button', { name: 'Gallery' })).toHaveAttribute(
    'aria-pressed',
    'true',
  )
  await expect(page.getByRole('button', { name: 'Large tiles' })).toHaveAttribute(
    'aria-pressed',
    'true',
  )

  // a picture opens large; a Ctrl-click selects
  await tiles.first().locator('.tile__open').click()
  const lightbox = page.locator('dialog.lightbox')
  await expect(lightbox.locator('.lightbox__about')).toContainText('1 / 2')
  await page.keyboard.press('Escape')
  await tiles
    .first()
    .locator('.tile__open')
    .click({ modifiers: ['Control'] })
  const bar = page.getByRole('region', { name: 'Selected files' })
  await expect(bar).toContainText('1 selected')

  // one is deleted from its tile
  await tiles.nth(1).hover()
  await tiles
    .nth(1)
    .getByRole('button', { name: /^Delete / })
    .click()
  await page.locator('dialog.files-delete').getByRole('button', { name: 'Delete file' }).click()
  await expect(tiles).toHaveCount(1)
})
