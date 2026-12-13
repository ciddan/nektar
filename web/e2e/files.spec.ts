import { expect, test } from './fixtures'
import { VISION_MODEL, chooseModel, png, send } from './helpers'

const imagePicker = "input[type=file][accept='image/*']"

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
  await expect(page.locator('.msg-user .msgimg')).toHaveCount(2)
  const chat = page.url()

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
  await expect(page.locator('.msg-user .msgimg')).toHaveCount(0)
  await expect(page.locator('.msg-user .deleted-picture')).toHaveCount(2)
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
  await expect(page.locator('.msg-user .msgimg')).toHaveCount(2)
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
  await page.waitForTimeout(700)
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
