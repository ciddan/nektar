// What the cards in Settings of the servers Nektar runs have in common (ServeCard.svelte): how the
// server is, the button that starts it, why it stopped and what is wrong with its settings, and
// whether it starts with Nektar. Against states the page is told of, not servers.
import type { Page } from '@playwright/test'
import { expect, test } from './fixtures'

const LLAMA = {
  available: true,
  url: 'http://127.0.0.1:18080',
  settings: {
    start: true,
    command: null,
    models_dir: null,
    idle_minutes: null,
    extra_args: '',
  },
  settings_error: null,
  config_file: '/etc/nektar.toml',
  log: '/var/log/llama-server.log',
  models_dir: '/m',
  default_models_dir: '/m',
  state: 'running',
  applied: true,
  error: null,
}

/** Opens llama.cpp's card, with its server as `now` has it. */
async function card(page: Page, app: string, now: object) {
  await page.route(
    (url) => url.pathname === '/llama/serve',
    (route) => route.fulfill({ json: { ...LLAMA, ...now } }),
  )
  await page.goto(app + '#settings/llama-serve')
  return page.locator('#llama-serve')
}

test('a server that failed says why, what is wrong with its settings, and can be started', async ({
  page,
  app,
}) => {
  const llama = await card(page, app, {
    state: 'failed',
    error: 'load failed\nno such file',
    settings_error: 'line 3: not a number',
  })
  await expect(llama.locator('.status')).toHaveText('Stopped with an error')
  await expect(llama.locator('.serve-error')).toHaveText('load failed\nno such file')
  await expect(llama.locator('.serve-problem')).toHaveText(
    "line 3: not a number. Nektar uses the defaults until it's fixed.",
  )
  await expect(llama.getByRole('button', { name: 'Start llama-server' })).toBeEnabled()
})

test('a server that is starting is waited for', async ({ page, app }) => {
  const llama = await card(page, app, { state: 'starting', error: 'an old one' })
  await expect(llama.getByRole('button', { name: 'Restart llama-server' })).toBeDisabled()
  // an error is of a server that failed
  await expect(llama.locator('.serve-error')).toHaveCount(0)
})

test('Start with Nektar is saved as pressed, one press at a time', async ({ page, app }) => {
  const llama = await card(page, app, {})
  const sent: unknown[] = []
  let letGo!: () => void
  const held = new Promise<void>((resolve) => (letGo = resolve))
  await page.route(
    (url) => url.pathname === '/llama/serve/settings',
    async (route) => {
      const settings = route.request().postDataJSON() as { start: boolean }
      sent.push(settings.start)
      if (sent.length === 1) await held
      await route.fulfill({ json: { ...LLAMA, settings: { ...LLAMA.settings, ...settings } } })
    },
  )
  const on = llama.getByRole('button', { name: 'On', exact: true })
  const off = llama.getByRole('button', { name: 'Off', exact: true })
  await expect(on).toHaveAttribute('aria-pressed', 'true')
  await off.click()
  await expect(on).toBeDisabled()
  await expect(off).toBeDisabled()
  letGo()
  await expect(off).toHaveAttribute('aria-pressed', 'true')
  await on.click()
  await expect(on).toHaveAttribute('aria-pressed', 'true')
  expect(sent).toEqual([false, true])
})

test('a key is sent once, its field emptied, and forgotten when the user says so', async ({
  page,
  app,
}) => {
  const REMOTE = {
    settings: { url: 'https://api.example.com/v1', models: [], name: null, context: null },
    name: 'example',
    can_save: true,
    has_key: true,
    error: null,
  }
  const sent: unknown[] = []
  await page.route(
    (url) => url.pathname.startsWith('/remote'),
    async (route) => {
      if (route.request().method() === 'GET') return route.fulfill({ json: REMOTE })
      sent.push((route.request().postDataJSON() as { key?: string | null }).key)
      await route.fulfill({ json: REMOTE })
    },
  )
  await page.goto(app + '#settings/remote-api')
  const field = page.getByLabel(/^API key/)
  await field.fill('  not-a-real-key ')
  await field.press('Tab')
  await expect(field).toHaveValue('')
  // spaces alone are no key
  await field.fill('   ')
  await field.press('Tab')
  await expect(field).toHaveValue('')
  await page.getByRole('button', { name: 'Forget key' }).click()
  await expect.poll(() => sent).toEqual(['not-a-real-key', null])
})
