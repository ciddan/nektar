import { expect, test } from './fixtures'
import { storeRequest } from './helpers'

const PORTRAITS = {
  name: 'Portraits',
  description: 'when the user wants a portrait',
  text: 'Make a portrait.',
  updated: 1,
}

test('an app is made in Settings, its key shown once, and a skill offered to it', async ({
  page,
  app,
}) => {
  await storeRequest(app, '/skills/portraits', 'PUT', PORTRAITS)
  await page.goto(`${app}/#settings`)
  await expect(page.getByRole('button', { name: 'Apps', exact: true })).toHaveAccessibleDescription(
    /None yet/,
  )
  await page.getByRole('button', { name: 'Apps', exact: true }).click()
  const drawer = page.getByRole('dialog', { name: 'Apps' })

  await drawer.getByLabel("New app's name").fill('Loom')
  await drawer.getByRole('button', { name: 'Add app' }).click()
  const shown = drawer.getByRole('status')
  await expect(shown).toContainText("Loom's key. Copy it now: it won't be shown again.")
  const key = (await shown.locator('code').textContent()) ?? ''
  expect(key).toMatch(/^nk_/)

  // the key opens /apps, and names its app
  const asked = await fetch(`${app}/apps`, { headers: { Authorization: `Bearer ${key}` } })
  expect(await asked.json()).toEqual({ version: 4, app: 'Loom' })
  const refused = await fetch(`${app}/apps`)
  expect(refused.status).toBe(401)

  // once dismissed, only its last four characters are left
  await shown.getByRole('button', { name: 'Done' }).click()
  await expect(drawer.getByRole('status')).toHaveCount(0)
  await expect(drawer).toContainText(`key …${key.slice(-4)}`)
  await expect(drawer).not.toContainText(key)

  // a skill is offered to it in the skill library
  await page.goto(`${app}/#skills`)
  const editor = page.getByRole('region', { name: 'Skill editor' })
  await page
    .getByRole('region', { name: 'Skills' })
    .locator('.menu__item', { hasText: 'Portraits' })
    .click()
  await editor.getByRole('checkbox', { name: 'Loom' }).check()
  await expect
    .poll(async () => (await (await storeRequest(app, '/apps')).json())[0].skills)
    .toEqual(['portraits'])

  // a new key stops the old one, after a second click
  await page.goto(`${app}/#settings/apps`)
  await drawer.getByRole('button', { name: 'New key' }).click()
  await expect(drawer).toContainText('The old one stops working at once.')
  await drawer.getByRole('button', { name: 'New key' }).click()
  const renewed = (await drawer.getByRole('status').locator('code').textContent()) ?? ''
  expect(renewed).not.toBe(key)
  expect((await fetch(`${app}/apps`, { headers: { Authorization: `Bearer ${key}` } })).status).toBe(
    401,
  )
})

test('the pictures apps send are kept as long, and as large, as Settings say', async ({
  page,
  app,
}) => {
  await page.goto(`${app}/#settings/apps`)
  const drawer = page.getByRole('dialog', { name: 'Apps' })
  const kept = drawer.getByLabel(/Kept for/)
  await expect(kept).toHaveValue('60')
  await kept.fill('2')
  await kept.press('Tab')
  // within its bounds
  await expect(kept).toHaveValue('5')
  await drawer.getByLabel(/Largest picture/).fill('32')
  await drawer.getByLabel(/Largest picture/).press('Tab')
  await expect
    .poll(async () => {
      const saved = await (await storeRequest(app, '/settings')).json()
      return [saved.appPictureMinutes, saved.appPictureMegabytes]
    })
    .toEqual([5, 32])
})
