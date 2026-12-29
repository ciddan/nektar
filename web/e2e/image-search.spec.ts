// Image search in a reply (search with kind images): the pictures found as a grid of the
// thumbnails the server keeps with the chat, one shown larger on a click with links to its page
// and to the picture; and Settings' image engines, results and safe search. The search itself,
// and the thumbnails fetched, are the server's tests': no test here reaches another site.
import { lastReply } from './chat'
import { expect, test } from './fixtures'
import { openConversation, png, seedConversations } from './helpers'
import { settingsSaved } from './saved'

/** Keeps a picture in the store, as a thumbnail the server fetched: its hash. */
async function kept(app: string, width: number, height: number): Promise<string> {
  const stored = await fetch(app + '/store/files', {
    method: 'POST',
    headers: { 'X-Nektar-UI': '1', 'Content-Type': 'image/png' },
    body: new Uint8Array(png(width, height)),
  })
  return ((await stored.json()) as { hash: string }).hash
}

test('the pictures found show as a grid, and one larger with its links', async ({ page, app }) => {
  const castle = await kept(app, 8, 6)
  const harbour = await kept(app, 6, 8)
  await seedConversations(app, [
    {
      id: 'pictures',
      title: 'Pictures of Kalmar',
      created: 1,
      messages: [
        { role: 'user', content: 'Show me Kalmar slott' },
        {
          role: 'assistant',
          content: 'Here is the castle.',
          steps: [
            {
              kind: 'imagesearch',
              q: 'Kalmar slott',
              state: 'ok',
              pictures: [
                {
                  id: castle.slice(0, 8),
                  title: 'Kalmar slott from the water',
                  page: 'https://example.com/kalmar',
                  image: 'https://example.com/kalmar.jpg',
                  size: [1600, 1067],
                  engine: 'bing images',
                  thumb: castle,
                },
                {
                  id: harbour.slice(0, 8),
                  title: 'The harbour',
                  page: 'https://photos.example.org/harbour',
                  image: 'https://photos.example.org/harbour.jpg',
                  thumb: harbour,
                },
              ],
            },
            {
              kind: 'view',
              path: '',
              picture: castle.slice(0, 8),
              title: 'Kalmar slott from the water',
              state: 'ok',
              size: [8, 6],
              hash: castle,
            },
          ],
        },
      ],
    },
  ])
  await page.goto(app)
  await openConversation(page, 'Pictures of Kalmar')

  const grid = lastReply(page).getByRole('figure', { name: 'Pictures found for Kalmar slott' })
  await expect(grid.locator('figcaption')).toHaveText('2 pictures for Kalmar slott')
  const thumbs = grid.getByRole('img')
  await expect(thumbs).toHaveCount(2)
  await expect(thumbs.first()).toHaveAttribute('alt', 'Kalmar slott from the water')
  // from the store, not from the sites they came from
  await expect(thumbs.first()).toHaveAttribute('src', /\/store\/attachments\/[0-9a-f]{64}\/thumb$/)
  // the picture the model looked at says which it was
  await expect(lastReply(page).getByText('Looked at Kalmar slott from the water')).toBeAttached()

  await grid.getByRole('button', { name: 'Kalmar slott from the water' }).click()
  const larger = page.locator('dialog.lightbox')
  await expect(larger).toBeVisible()
  await expect(larger.locator('.lightbox__caption')).toHaveText(
    /^Kalmar slott from the water · 1,?600×1,?067 · example\.com$/,
  )
  await expect(larger.getByRole('link', { name: 'Its page' })).toHaveAttribute(
    'href',
    'https://example.com/kalmar',
  )
  await expect(larger.getByRole('link', { name: 'The picture' })).toHaveAttribute(
    'href',
    'https://example.com/kalmar.jpg',
  )
  await expect(larger.getByRole('button', { name: 'Go to message' })).toHaveCount(0)
  // the next one, by its arrow
  await page.keyboard.press('ArrowRight')
  await expect(larger.locator('.lightbox__caption')).toHaveText('The harbour · photos.example.org')
  await page.keyboard.press('Escape')
  await expect(larger).toHaveCount(0)

  // kept with the chat
  await page.reload()
  await expect(lastReply(page).getByRole('figure').getByRole('img')).toHaveCount(2)
})

test('Settings lists the image engines, with DuckDuckGo off, and keeps the choices', async ({
  page,
  appWithSearx: app,
}) => {
  await page.goto(app + '/#settings/web-search')
  const card = page.locator('#web-search')
  const images = card.locator('section', { hasText: 'Image engines' })
  await expect(images).toBeVisible()
  await expect(images.locator('.group-name')).toHaveText(['Image search'])
  await expect(
    images.getByRole('switch', { name: 'Turn off bing images', exact: true }),
  ).toBeVisible()
  await expect(
    images.getByRole('switch', { name: 'Turn on duckduckgo images', exact: true }),
  ).toBeVisible()

  // DuckDuckGo's, which Nektar leaves off, turned on; Bing's turned off
  await images.getByRole('switch', { name: 'Turn on duckduckgo images', exact: true }).click()
  await images.getByRole('switch', { name: 'Turn off bing images', exact: true }).click()
  await expect(
    images.getByRole('switch', { name: 'Turn on bing images', exact: true }),
  ).toBeVisible()

  const results = images.getByLabel(/Image results/)
  await results.fill('20')
  await results.blur()
  await images.getByRole('button', { name: 'Strict' }).click()
  await expect(images.getByRole('button', { name: 'Strict' })).toHaveAttribute(
    'aria-pressed',
    'true',
  )

  const rounds = card.getByLabel(/Rounds of searches and pages/)
  await expect(rounds).toHaveValue('10')
  await rounds.fill('400')
  await rounds.blur()
  await expect(rounds).toHaveValue('100')

  await settingsSaved(app, { imageResults: 20, imageSafeSearch: 'strict', webRounds: 100 })
  await page.reload()
  await expect(rounds).toHaveValue('100')
  await expect(
    images.getByRole('switch', { name: 'Turn off duckduckgo images', exact: true }),
  ).toBeVisible()
  await expect(
    images.getByRole('switch', { name: 'Turn on bing images', exact: true }),
  ).toBeVisible()
  await expect(images.getByLabel(/Image results/)).toHaveValue('20')
  await expect(images.getByRole('button', { name: 'Strict' })).toHaveAttribute(
    'aria-pressed',
    'true',
  )
  const stored = (await (
    await fetch(app + '/store/settings', { headers: { 'X-Nektar-UI': '1' } })
  ).json()) as Record<string, unknown>
  expect([stored.imageResults, stored.imageSafeSearch, stored.webRounds]).toEqual([
    20,
    'strict',
    100,
  ])
})
