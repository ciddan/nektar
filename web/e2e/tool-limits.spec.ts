// Settings' limits on what one answer's tools may do: each stands on its feature's card with its
// default, keeps within its bounds, and reaches the server.
import { expect, test } from './fixtures'
import { storeRequest } from './helpers'

// by card: the field, the setting, its default, its least and its most
const cards = {
  'web-search': [
    ['Results of a search', 'webResults', 6, 1, 10],
    ['Page the model reads', 'webPageChars', 4000, 500, 100000],
    ['Text file the model reads', 'webTextChars', 12000, 1000, 100000],
    ['Maps in one answer', 'maps', 3, 1, 50],
    ['Places on a map', 'mapPlaces', 10, 1, 50],
  ],
  comfyui: [
    ['Time a workflow run may take', 'imageMinutes', 10, 1, 240],
    ['Runs in the background at once', 'imagesAtOnce', 4, 1, 50],
  ],
  'advanced-tools': [
    ['Clones in one answer', 'clones', 3, 1, 50],
    ['Installs in one answer', 'installs', 3, 1, 50],
  ],
} as const

for (const [card, fields] of Object.entries(cards))
  test(`the limits on the ${card} card start as they were, and are kept within bounds`, async ({
    page,
    appWithLlama,
  }) => {
    await page.goto(`${appWithLlama}/#settings/${card}`)
    for (const [label, key, start, least, most] of fields) {
      const field = page.locator(`#${card}`).getByLabel(label)
      const stored = async () => (await (await storeRequest(appWithLlama, '/settings')).json())[key]
      await expect(field).toHaveValue(String(start))
      for (const [typed, kept] of [
        [most + 1, most],
        [least - 1, least],
        [least + 1, least + 1],
      ]) {
        await field.fill(String(typed))
        await field.blur()
        await expect(field).toHaveValue(String(kept))
        await expect.poll(stored).toBe(kept)
      }
    }
  })
