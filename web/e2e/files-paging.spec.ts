// The Files page with more files than a page: read a page at a time as the list scrolls, only
// what is on screen drawn, searched on the server, and deleted without gaps or doubles.
import type { Page } from '@playwright/test'
import { seedFiles } from '../scripts/seed-files'
import { expect, test } from './fixtures'
import { storeRequest } from './helpers'
import { settingsSaved } from './saved'

test.describe.configure({ timeout: 60_000 })

/** Seeds about 300 small files in 15 chats over a week, and answers how many the server has. */
async function seeded(app: string) {
  await seedFiles(app, { files: 300, side: 48, days: 7, chats: 15 })
  const page = (await (await storeRequest(app, '/files?limit=1')).json()) as {
    counts: { all: number }
  }
  return page.counts.all
}

/** Once the page has drawn what it was scrolled to: it hears of the scroll in the next frame, and
 * has drawn by the one after. */
const drawn = (page: Page) =>
  page.evaluate(
    () => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))),
  )

/** Scrolls the Files page to its end, a screen at a time, and answers every file's name it
 * showed on the way, in order, each once. */
async function scrollThrough(page: Page) {
  const body = page.locator('.page__body')
  await body.evaluate((el) => el.scrollTo(0, 0))
  await drawn(page)
  const seen: string[] = []
  for (let screens = 0; screens < 200; screens++) {
    const names = await page
      .locator('.file-row__name, .tile__open')
      .evaluateAll((all) =>
        all.map((element) => element.getAttribute('aria-label') ?? element.textContent ?? ''),
      )
    for (const name of names) if (!seen.includes(name)) seen.push(name)
    const { atEnd, more, height } = await body.evaluate((el) => {
      el.scrollBy(0, el.clientHeight)
      return {
        atEnd: el.scrollTop + el.clientHeight >= el.scrollHeight - 1,
        more: document.querySelector('.files-more') !== null,
        height: el.scrollHeight,
      }
    })
    if (atEnd && !more) break
    // the end of those read so far: the next ones make the page longer
    if (atEnd) await expect.poll(() => body.evaluate((el) => el.scrollHeight)).not.toBe(height)
    await drawn(page)
  }
  return seen
}

test('the list reads the files a page at a time and draws only those on screen', async ({
  page,
  app,
}) => {
  const total = await seeded(app)
  expect(total).toBeGreaterThan(250)
  const pages: string[] = []
  page.on('request', (request) => {
    if (request.url().includes('/store/files?')) pages.push(request.url())
  })
  await page.goto(app + '#files')
  await expect(page.locator('.files-total')).toContainText(`${total} files`)
  await expect(page.locator('.file-row').first()).toBeVisible()
  // one page asked for, and only a screenful or two of rows drawn
  expect(pages).toHaveLength(1)
  expect(await page.locator('.file-row').count()).toBeLessThan(60)
  // each picture as its thumbnail, not the picture itself
  await expect(page.locator('.file-row__thumb img[src$="/thumb"]').first()).toBeVisible()

  const seen = await scrollThrough(page)
  expect(seen).toHaveLength(total)
  expect(pages.length).toBeGreaterThanOrEqual(Math.ceil(total / 100))
  expect(pages.at(-1)).toContain('after=')
  // the oldest at the end, and still only what is on screen
  expect(seen.at(-1)).toMatch(/^photo-0000[01]\.png$/)
  expect(await page.locator('.file-row').count()).toBeLessThan(60)
})

test('the search finds files not read yet, across pages', async ({ page, app }) => {
  await seeded(app)
  await page.goto(app + '#files')
  await expect(page.locator('.file-row').first()).toBeVisible()
  // the oldest chat's file, far past the first page
  const notes = page.locator('.file-row__name', { hasText: 'notes-00002.md' })
  await expect(notes).toHaveCount(0)
  await page.getByRole('searchbox', { name: 'Search files and chats' }).fill('notes-00002')
  await expect(page.locator('.file-row')).toHaveCount(1)
  await expect(notes).toBeVisible()

  // a chat's title: its files only, counted under each filter
  await page.getByRole('searchbox', { name: 'Search files and chats' }).fill('Heron sightings 1')
  const show = page.getByRole('group', { name: 'Show' })
  await expect(show.getByRole('button', { name: /^All/ })).toHaveText('All20')
  await expect(show.getByRole('button', { name: /^Generated/ })).toHaveText('Generated9')
  await show.getByRole('button', { name: /^Generated/ }).click()
  await expect(page.locator('.files-total')).toContainText('9 files')
  await expect(page.locator('.file-row__chat').first()).toHaveText('Heron sightings 1')

  await page.getByRole('searchbox', { name: 'Search files and chats' }).fill('nothing like it')
  await expect(
    page.getByRole('heading', { name: 'No files match “nothing like it”' }),
  ).toBeVisible()
})

test('a file deleted while the list scrolls leaves no gap and no double', async ({ page, app }) => {
  const total = await seeded(app)
  await page.goto(app + '#files')
  await expect(page.locator('.file-row').first()).toBeVisible()
  // down past the first page, which reads the second, then one there goes
  const second = page.waitForResponse((response) => response.url().includes('after='))
  await page.locator('.page__body').evaluate((body) => body.scrollBy(0, 120 * 52))
  await second
  const name = (await page.locator('.file-row__name').nth(20).textContent())!
  const row = page.locator('.file-row', { has: page.getByText(name, { exact: true }) })
  await row.hover()
  await row.getByRole('button', { name: /^Delete / }).click()
  await page.locator('dialog.files-delete').getByRole('button', { name: 'Delete file' }).click()
  await expect(page.locator('.files-total')).toContainText(`${total - 1} files`)

  const seen = await scrollThrough(page)
  expect(seen).toHaveLength(total - 1)
  expect(seen).not.toContain(name)
})

test('the gallery draws only the tiles on screen, and all of them can be selected', async ({
  page,
  app,
}) => {
  const total = await seeded(app)
  await page.goto(app + '#files')
  await page.getByRole('button', { name: 'Gallery' }).click()
  const tiles = page.locator('.tile')
  await expect(tiles.first()).toBeVisible()
  await page.getByRole('button', { name: 'Small tiles' }).click()
  expect(await tiles.count()).toBeLessThan(200)
  // a picture's tile as its thumbnail, in its own shape
  const picture = tiles.filter({ has: page.locator('img') }).first()
  await expect(picture.locator('img[src$="/thumb"]')).toBeVisible()

  const seen = await scrollThrough(page)
  expect(seen).toHaveLength(total)
  expect(await tiles.count()).toBeLessThan(200)

  // Select all reads what is left, and the bar counts them all
  await settingsSaved(app, { filesView: 'gallery', filesTile: 'small' })
  await page.reload()
  await page.getByRole('button', { name: 'Select', exact: true }).click()
  await tiles.first().getByRole('checkbox').check()
  const bar = page.getByRole('region', { name: 'Selected files' })
  await bar.getByRole('button', { name: `Select all ${total}` }).click()
  await expect(bar).toContainText(`${total} selected`)
  await bar.getByRole('button', { name: `Delete ${total} files` }).click()
  await page
    .locator('dialog.files-delete')
    .getByRole('button', { name: `Delete ${total} files` })
    .click()
  await expect(page.getByRole('heading', { name: 'No files yet' })).toBeVisible()
})
