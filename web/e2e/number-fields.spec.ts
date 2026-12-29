// The number fields of Settings (NumberField.svelte): what each kind saves of what is typed, and
// what the field shows then, also when the server refuses it.
import type { Locator, Page } from '@playwright/test'
import { FAKE_RUNPOD_KEY, FAKE_RUNPOD_TEMPLATE } from './backend'
import { expect, test } from './fixtures'

async function type(field: Locator, text: string) {
  await field.fill(text)
  await field.press('Tab')
}

/** The settings that `action` has the page save at `path`. */
async function saved(page: Page, path: string, action: () => Promise<void>) {
  const [request] = await Promise.all([
    page.waitForRequest((r) => r.method() === 'POST' && new URL(r.url()).pathname === path),
    action(),
  ])
  await request.response()
  return request.postDataJSON() as Record<string, unknown>
}

async function openRunPod(page: Page, app: string) {
  const response = await fetch(app + '/runpod/settings', {
    method: 'POST',
    headers: { 'X-Nektar-UI': '1', 'Content-Type': 'application/json' },
    body: JSON.stringify({ template: FAKE_RUNPOD_TEMPLATE, key: FAKE_RUNPOD_KEY }),
  })
  expect(response.status).toBe(200)
  await page.goto(app + '#settings/runpod')
  const card = page.locator('#runpod')
  await expect(card.locator('.status')).toHaveText('Ready · $42.18 left')
  return card
}

test("a runner's number is none when it is left empty, and stays as typed when it is refused", async ({
  page,
  appStartingLlama,
}) => {
  await page.goto(appStartingLlama + '#settings/llama-serve')
  const card = page.locator('#llama-serve')
  const idle = card.getByLabel('Free a model after')
  const path = '/llama/serve/settings'
  expect(await saved(page, path, () => type(idle, '15'))).toMatchObject({ idle_minutes: 15 })
  await expect(card.locator('.status')).not.toHaveText('Applying…')
  expect(await saved(page, path, () => type(idle, ''))).toMatchObject({ idle_minutes: null })
  // (llama-server starts again with it)
  await expect(card.locator('.status')).toHaveText('Running, started by Nektar')

  await page.route('**' + path, (route) =>
    route.fulfill({ status: 400, json: { error: { message: 'That is too long.' } } }),
  )
  await type(idle, '99999')
  await expect(card.locator('.serve-problem')).toHaveText('That is too long.')
  await expect(idle).toHaveValue('99999')
})

test('speech is saved as typed, to the hundredth, and as it was when no number is typed', async ({
  page,
  appWithLlama,
}) => {
  await page.goto(appWithLlama + '#settings/speech')
  const card = page.locator('#kokoro-serve')
  const path = '/kokoro/serve/settings'
  const speed = card.getByLabel('Speed')
  expect(await saved(page, path, () => type(speed, '1.15'))).toMatchObject({ speed: 1.15 })
  await expect(card.locator('.status')).not.toHaveText('Applying…')
  expect(await saved(page, path, () => type(speed, ''))).toMatchObject({ speed: 1.15 })
  const ahead = card.getByLabel('Made ahead')
  expect(await saved(page, path, () => type(ahead, '45'))).toMatchObject({ ahead_seconds: 45 })
})

test("RunPod's fields show what is saved, whatever was typed", async ({
  page,
  appWithRunPod: app,
}) => {
  const card = await openRunPod(page, app)
  let saves = 0
  page.on('request', (r) => {
    if (r.method() === 'POST' && r.url().endsWith('/runpod/settings')) saves++
  })
  const idle = card.getByLabel('Ends when idle')
  const tries = card.getByLabel('Pods to try')
  await card.locator('summary', { hasText: 'Limits' }).click()
  for (const odd of ['0', '-3', '2.5', '']) {
    await type(idle, odd)
    await expect(idle).toHaveValue('10')
    await type(tries, odd)
    await expect(tries).toHaveValue('3')
  }
  // none of those is a number of minutes or of pods, so none was asked for
  expect(saves).toBe(0)
})

test("a limit's error is its own, not that of a field refused meanwhile", async ({
  page,
  appWithRunPod: app,
}) => {
  const card = await openRunPod(page, app)
  await card.locator('summary', { hasText: 'Limits' }).click()

  // RunPod takes its time to say what the account has, which each save asks again
  let letGo = () => {}
  const held = new Promise<void>((resolve) => (letGo = resolve))
  await page.route('**/runpod/account', async (route) => {
    await held
    await route.continue()
  })
  await saved(page, '/runpod/settings', () => type(card.getByLabel('Pods to try'), '2'))
  const cap = card.getByLabel('Most a pod may cost')
  await expect(cap).toBeEnabled()
  await type(cap, '5000')
  const refused = 'The cap, in dollars, must be between 1 and 1000.'
  await expect(card.locator('.serve-problem')).toHaveText(refused)
  letGo()
  await expect(card.locator('.status')).toHaveText('Ready · $42.18 left')
  await expect(cap).toHaveValue('50')

  await expect(card.locator('.limits').getByRole('alert')).toHaveCount(0)
  await expect(card.locator('.serve-problem')).toHaveText(refused)
})

test('a limit beyond its bounds shows what it was taken as, each time', async ({ page, app }) => {
  await page.goto(app + '#settings/general')
  const days = page.getByLabel(/^Deleted chats stay in the bin/)
  const most = Number(await days.getAttribute('max'))
  await type(days, String(most + 1))
  await expect(days).toHaveValue(String(most))
  // the setting stays as it is this time, and the field goes back all the same
  await type(days, String(most + 2))
  await expect(days).toHaveValue(String(most))
})

test('a refused limit says why beside the limits, and nowhere else', async ({
  page,
  appWithRunPod: app,
}) => {
  const card = await openRunPod(page, app)
  await card.locator('summary', { hasText: 'Limits' }).click()
  await type(card.getByLabel('Pods to try'), '50')
  await expect(card.locator('.limits').getByRole('alert')).toBeVisible()
  await expect(card.locator('.serve-problem')).toHaveCount(1)
  // and it goes as another number is typed
  await type(card.getByLabel('Pods to try'), '2')
  await expect(card.locator('.serve-problem')).toHaveCount(0)
})

test('without a config file to save in, no number can be changed', async ({
  page,
  appWithRunPod: app,
}) => {
  const answered = await fetch(app + '/runpod', { headers: { 'X-Nektar-UI': '1' } })
  const status = (await answered.json()) as object
  await page.route('**/runpod', (route) => route.fulfill({ json: { ...status, can_save: false } }))
  await page.goto(app + '#settings/runpod')
  const card = page.locator('#runpod')
  await expect(card).toContainText('Nektar has no config file')
  await expect(card.getByLabel('Most a pod may cost')).toBeDisabled()
  await card.locator('summary', { hasText: 'Limits' }).click()
  await expect(card.getByLabel('Pods to try')).toBeDisabled()
})
