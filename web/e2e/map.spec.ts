// A map in a reply (show_map): the places on a map with a pin each and a card beside it, one
// place at a time when there are several, and a line that says when none was found. The tiles'
// style is a stand-in, so the test never reaches OpenFreeMap.
import type { Page } from '@playwright/test'
import { lastReply } from './chat'
import { expect, test } from './fixtures'
import { openConversation, png, seedConversations } from './helpers'

/** A style with no tiles, in place of OpenFreeMap's. */
async function standInTiles(page: Page) {
  await page.route('https://tiles.openfreemap.org/**', (route) =>
    route.fulfill({
      json: {
        version: 8,
        sources: {},
        layers: [{ id: 'background', type: 'background', paint: { 'background-color': '#888' } }],
      },
    }),
  )
}

test('a map shows its places, a card for each, and the one not found', async ({ page, app }) => {
  const stored = await fetch(app + '/store/files', {
    method: 'POST',
    headers: { 'X-Nektar-UI': '1', 'Content-Type': 'image/png' },
    body: new Uint8Array(png(8, 6)),
  })
  const { hash } = (await stored.json()) as { hash: string }
  await seedConversations(app, [
    {
      id: 'kalmar',
      title: 'Kalmar',
      created: 1,
      messages: [
        { role: 'user', content: 'Where are Kalmar and its castle?' },
        {
          role: 'assistant',
          content: 'Kalmar is on the coast of Småland.',
          steps: [
            {
              kind: 'map',
              asked: ['Kalmar', 'Kalmar slott', 'Kalmar Nyckelhamn'],
              state: 'ok',
              places: [
                {
                  asked: 'Kalmar',
                  name: 'Kalmar',
                  kind: 'city',
                  in: 'Kalmar County, Sweden',
                  lat: 56.6634,
                  lon: 16.3567,
                  bounds: [16.25, 56.62, 16.42, 56.71],
                  osm: 'https://www.openstreetmap.org/relation/935485',
                  wikipedia: 'https://en.wikipedia.org/wiki/Kalmar',
                  summary: 'Kalmar is a city in the southeast of Sweden.',
                  picture: hash,
                },
                {
                  asked: 'Kalmar slott',
                  name: 'Kalmar slott',
                  kind: 'castle',
                  lat: 56.6589,
                  lon: 16.354,
                },
              ],
              missing: ['Kalmar Nyckelhamn'],
            },
            {
              kind: 'map',
              asked: ['Atlantis'],
              state: 'err',
              err: 'not found',
              places: [],
              missing: ['Atlantis'],
            },
          ],
        },
      ],
    },
  ])
  await standInTiles(page)
  await page.goto(app)
  await openConversation(page, 'Kalmar')

  const map = lastReply(page).locator('.mapstep').first()
  await expect(map.locator('.mapstep__line span').first()).toHaveText('Shows 2 places on a map')
  await expect(map.locator('.mapstep__line small')).toHaveText('1 not found')
  // a numbered pin for each place, on the map the library drew
  await expect(map.locator('canvas.maplibregl-canvas')).toBeVisible()
  await expect(map.locator('.map-pin')).toHaveText(['1', '2'])
  await expect(map.locator('.maplibregl-ctrl-attrib')).toBeAttached()

  // the card: the first place, with its picture, what it is, where, and its links
  const card = map.locator('.place-card')
  await expect(card.locator('.place-card__name')).toHaveText('Kalmar')
  await expect(card.locator('.place-card__kind')).toHaveText('City')
  await expect(card.locator('.place-card__in')).toHaveText('Kalmar County, Sweden')
  await expect(card.locator('.place-card__summary')).toHaveText(
    'Kalmar is a city in the southeast of Sweden.',
  )
  await expect(card.locator('.place-card__pic')).toHaveAttribute(
    'src',
    /\/store\/attachments\/[0-9a-f]{64}\/preview$/,
  )
  await expect(card.getByRole('link', { name: 'Wikipedia' })).toHaveAttribute(
    'href',
    'https://en.wikipedia.org/wiki/Kalmar',
  )
  await expect(card.locator('.place-card__at')).toHaveText('56.6634° N, 16.3567° E')
  await expect(card.locator('.place-card__missing')).toHaveText('Not found: Kalmar Nyckelhamn')
  await expect(card.locator('.place-card__nav small')).toHaveText('Place 1 of 2')

  // the next place, by the card's arrow or its pin
  await card.getByRole('button', { name: 'The next place' }).click()
  await expect(card.locator('.place-card__name')).toHaveText('Kalmar slott')
  await expect(card.locator('.place-card__kind')).toHaveText('Castle')
  await expect(card.locator('.place-card__pic')).toHaveCount(0)
  await expect(map.locator('.map-pin.is-chosen')).toHaveText('2')
  await map.locator('.map-pin', { hasText: '1' }).click()
  await expect(card.locator('.place-card__nav small')).toHaveText('Place 1 of 2')

  // full size, and back with Escape, the reply left alone
  await map.getByRole('button', { name: 'Show the map full size' }).click()
  await expect(map).toHaveClass(/big/)
  const full = await map.boundingBox()
  expect(full!.width).toBeGreaterThan(1000)
  await page.keyboard.press('Escape')
  await expect(map).not.toHaveClass(/big/)

  // none found: no map, and the line says so
  const none = lastReply(page).locator('.mapstep').nth(1)
  await expect(none).toHaveClass(/is-err/)
  await expect(none.locator('.mapstep__line span').first()).toHaveText("Couldn't find Atlantis")
  await expect(none.locator('.why')).toHaveText('not found')
  await expect(none.locator('.mapstep__body')).toHaveCount(0)
})

test('on a phone, the card goes under the map', async ({ page, app }) => {
  await seedConversations(app, [
    {
      id: 'oland',
      title: 'Öland',
      created: 1,
      messages: [
        { role: 'user', content: 'Where is Öland?' },
        {
          role: 'assistant',
          content: 'Off the coast.',
          steps: [
            {
              kind: 'map',
              asked: ['Öland'],
              state: 'ok',
              places: [{ asked: 'Öland', name: 'Öland', kind: 'island', lat: 56.75, lon: 16.65 }],
              missing: [],
            },
          ],
        },
      ],
    },
  ])
  await page.setViewportSize({ width: 390, height: 800 })
  await standInTiles(page)
  await page.goto(app)
  await openConversation(page, 'Öland')
  const map = lastReply(page).locator('.mapstep')
  await expect(map.locator('.mapstep__line span').first()).toHaveText('Shows Öland on a map')
  await expect(map.locator('.map-pin')).toHaveCount(1)
  const drawn = await map.locator('.mapstep__map').boundingBox()
  const card = await map.locator('.place-card').boundingBox()
  expect(drawn!.height).toBe(230)
  expect(card!.y).toBeGreaterThanOrEqual(drawn!.y + drawn!.height)
  await expect(map.locator('.place-card__nav')).toHaveCount(0)
})
