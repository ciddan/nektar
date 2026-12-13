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
