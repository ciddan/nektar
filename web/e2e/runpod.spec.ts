// RunPod, set up in Settings: its key, the pod template, and the GPUs to rent. Against the
// stand-in RunPod, never the real one.
import { readFileSync } from 'node:fs'
import { FAKE_RUNPOD_KEY, FAKE_RUNPOD_TEMPLATE } from './backend'
import { expect, test } from './fixtures'

test('RunPod is set up in Settings, and says what the account has', async ({
  page,
  appWithRunPod: app,
}, testInfo) => {
  await page.goto(app + '#settings/runpod')
  const card = page.locator('#runpod')
  const status = card.locator('.status')
  await expect(status).toHaveText('Not set up')

  // a wrong key is told once, not for each thing asked with it
  const key = card.getByLabel('API key')
  await key.fill('rpa_wrong')
  await key.press('Tab')
  await expect(status).toHaveText('Needs a look')
  await expect(card.locator('.serve-problem')).toHaveText('RunPod refused the API key.')

  await key.fill(FAKE_RUNPOD_KEY)
  await key.press('Tab')
  await expect(status).toHaveText('No template chosen')
  // the field never shows the saved key, which is beside the config file, not in it
  await expect(key).toHaveValue('')
  await expect(key).toHaveAttribute('placeholder', /^Saved/)
  const backend = testInfo.outputPath('backend')
  expect(readFileSync(`${backend}/runpod-api-key`, 'utf8').trim()).toBe(FAKE_RUNPOD_KEY)
  expect(readFileSync(`${backend}/config.toml`, 'utf8')).not.toContain(FAKE_RUNPOD_KEY)

  const template = card.getByLabel('Pod template')
  await template.fill(FAKE_RUNPOD_TEMPLATE)
  await template.press('Tab')
  await expect(status).toHaveText('Ready · $42.18 left')
  await expect(card).toContainText('AI Toolkit · ostris/aitoolkit:0.14.8 · 20 GB volume disk')

  // the GPUs, in the order they are tried
  const gpus = card.locator('.gpus li')
  await expect(gpus).toHaveCount(2)
  await expect(gpus.nth(0)).toContainText('96 GB · $2.69 an hour · few free')
  await card
    .getByLabel('Add a GPU')
    .selectOption({ label: 'RTX 5090 · 32 GB · $1.39 an hour · none free now' })
  await expect(gpus).toHaveCount(3)
  await card.getByRole('button', { name: 'Try RTX 5090 first' }).click()
  await expect(gpus.nth(0)).toContainText('RTX 5090')
  await card.getByRole('button', { name: 'Remove RTX PRO 6000 WK' }).click()
  await expect(gpus).toHaveCount(2)

  // a cap that makes no sense is refused, and the field goes back to the saved one
  const cap = card.getByLabel('Most a pod may cost')
  await cap.fill('5000')
  await cap.press('Tab')
  await expect(card.locator('.serve-problem')).toHaveText(
    'The cap, in dollars, must be between 1 and 1000.',
  )
  await expect(cap).toHaveValue('50')
  await cap.fill('20')
  await cap.press('Tab')
  await expect(card.locator('.serve-problem')).toHaveCount(0)

  // and it is all there again on a new visit
  await page.reload()
  await expect(status).toHaveText('Ready · $42.18 left')
  await expect(cap).toHaveValue('20')
  await expect(gpus.nth(0)).toContainText('RTX 5090')

  await card.getByRole('button', { name: 'Forget key' }).click()
  await expect(status).toHaveText('Not set up')
})

test('a rented pod is shown with what it costs, and ended', async ({
  page,
  appWithRunPod: app,
}) => {
  const post = async (path: string, body: unknown) => {
    const response = await fetch(app + path, {
      method: 'POST',
      headers: { 'X-Nektar-UI': '1', 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    })
    expect(response.status).toBe(200)
  }
  await post('/runpod/settings', { template: FAKE_RUNPOD_TEMPLATE, key: FAKE_RUNPOD_KEY })
  await page.goto(app + '#settings/runpod')
  const card = page.locator('#runpod')
  await expect(card.locator('.status')).toHaveText('Ready · $42.18 left')
  // nothing rented, and nothing on the card that would
  await expect(card.getByTestId('rental')).toHaveCount(0)

  await post('/runpod/pods', {
    cap_usd: 20,
    gpus: [{ id: 'NVIDIA RTX PRO 6000 Blackwell Server Edition', price: 2.69 }],
  })
  await page.reload()
  const rental = card.getByTestId('rental')
  await expect(rental).toContainText('of at most $20.00 · $2.69 an hour · US-NC-1 · nektar-')
  await rental.getByRole('button', { name: 'End', exact: true }).click()
  await expect(rental).toContainText('not fetched yet is lost')
  await rental.getByRole('button', { name: 'Cancel' }).click()
  await rental.getByRole('button', { name: 'End', exact: true }).click()
  await rental.getByRole('button', { name: 'End the pod' }).click()
  await expect(rental).toHaveText('The last pod cost about $0.00. You ended it.')
})
