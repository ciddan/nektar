// RunPod, set up in Settings: its key, the pod template, and the GPUs to rent. Against the
// stand-in RunPod, never the real one.
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { strToU8, zipSync } from 'fflate'
import { FAKE_RUNPOD_KEY, FAKE_RUNPOD_TEMPLATE } from './backend'
import { expect, test } from './fixtures'
import { holdClock, learns, stopClock } from './page-clock'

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

  // how many trainings the pod gets at once
  const atOnce = card.getByLabel('Trainings on a pod at once')
  await expect(atOnce).toHaveValue('10')
  await atOnce.fill('4')
  await atOnce.press('Tab')
  await expect.poll(() => readFileSync(`${backend}/config.toml`, 'utf8')).toContain('at_once = 4')

  // the limits, folded away; what is wrong with one is said beside them
  await card.locator('summary', { hasText: 'Limits' }).click()
  const tries = card.getByLabel('Pods to try')
  await expect(tries).toHaveValue('3')
  await tries.fill('50')
  await tries.press('Tab')
  await expect(card.locator('.limits').getByRole('alert')).toHaveText(
    'The pods tried for one approval must be between 1 and 10.',
  )
  await expect(tries).toHaveValue('3')
  await tries.fill('2')
  await tries.press('Tab')
  await expect
    .poll(() => readFileSync(`${backend}/config.toml`, 'utf8'))
    .toContain('pods_tried = 2')
  await expect(card.getByRole('alert')).toHaveCount(0)

  // where trained LoRAs go in ComfyUI
  const folder = card.getByLabel('LoRA subfolder')
  await folder.fill('../elsewhere')
  await folder.press('Tab')
  await expect(card.locator('.serve-problem')).toContainText("can't be a folder of LoRAs")
  await folder.fill('krea 2/characters')
  await folder.press('Tab')
  await expect(card.locator('.serve-problem')).toHaveCount(0)
  await expect
    .poll(() => readFileSync(`${backend}/config.toml`, 'utf8'))
    .toContain('lora_folder = "krea 2/characters"')
  expect(readFileSync(`${backend}/config.toml`, 'utf8')).toContain('cap_usd = 20')

  // and it is all there again on a new visit
  await page.reload()
  await expect(folder).toHaveValue('krea 2/characters')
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
  const headers = { 'X-Nektar-UI': '1', 'Content-Type': 'application/json' }
  const post = async (path: string, body: unknown) => {
    const response = await fetch(app + path, {
      method: 'POST',
      headers,
      body: JSON.stringify(body),
    })
    expect(response.status).toBe(200)
  }
  await post('/runpod/settings', { template: FAKE_RUNPOD_TEMPLATE, key: FAKE_RUNPOD_KEY })
  await holdClock(page)
  await page.goto(app + '#settings/runpod')
  const card = page.locator('#runpod')
  await expect(card.locator('.status')).toHaveText('Ready · $42.18 left')
  // nothing rented, and nothing on the card that would
  await expect(card.getByTestId('rental')).toHaveCount(0)

  await post('/runpod/pods', {
    cap_usd: 20,
    gpus: [{ id: 'NVIDIA RTX PRO 6000 Blackwell Server Edition', price: 2.69 }],
  })
  // once the server has it, the page shows it as it loads, before it looks again
  const rented = async () => (await fetch(app + '/runpod/pods', { headers })).json()
  await expect.poll(rented).toMatchObject({ pods: [{ data_center: 'US-NC-1' }] })
  await stopClock(page)
  await page.reload()
  const rental = card.getByTestId('rental')
  await expect(rental).toContainText('of at most $20.00 · $2.69 an hour · US-NC-1 · nektar-')
  // AI Toolkit's own page there, with the password Nektar chose
  await expect(rental.getByRole('link', { name: 'AI Toolkit' })).toHaveAttribute(
    'href',
    /\/proxy\/fakepod1$/,
  )
  await expect(rental.locator('code')).toHaveText(/^[0-9a-f]{32,}$/)
  await rental.getByRole('button', { name: 'End', exact: true }).click()
  await expect(rental).toContainText('What was trained so far is fetched first')
  await rental.getByRole('button', { name: 'Cancel' }).click()
  await rental.getByRole('button', { name: 'End', exact: true }).click()
  await rental.getByRole('button', { name: 'End the pod' }).click()
  // the answer to that is shown at once: the pod is ending, or has ended already
  await expect(rental).toContainText(/^Ending|The last pod cost about/)
  // RunPod is rid of it a moment later, which the page has to ask for
  await learns(page, rental, 'The last pod cost about')
  await expect(rental).toHaveText('The last pod cost about $0.00. You ended it.')
})

test.describe('trainings that go on for longer than the test', () => {
  test.use({ trainingLooks: 1000 })

  test('trainings are shown in their turn, and one can be stopped', async ({
    page,
    appWithRunPod: app,
  }) => {
    const post = async (path: string, body: string | Uint8Array<ArrayBuffer>, type: string) => {
      const headers = { 'X-Nektar-UI': '1', 'Content-Type': type }
      const response = await fetch(app + path, { method: 'POST', headers, body })
      expect(response.status, path).toBe(200)
      return response.json()
    }
    const postJson = (path: string, body: unknown) =>
      post(path, JSON.stringify(body), 'application/json')
    await postJson('/runpod/settings', { template: FAKE_RUNPOD_TEMPLATE, key: FAKE_RUNPOD_KEY })

    const template = join(import.meta.dirname, '../../crates/nektar-server/tests/ostris_config.yml')
    const config = readFileSync(template, 'utf8').replaceAll(/<\w+>/g, 'mira')
    const set = zipSync({
      'ostris_config.yml': strToU8(config),
      'images/mira-01.jpg': new Uint8Array([0xff, 0xd8, 0xff, 0xe0]),
      'images/mira-01.txt': strToU8('mira at sea'),
    })
    const { hash } = await post('/store/files', new Uint8Array(set), 'application/zip')
    const names = ['mira', 'nova', 'orla']
    const trainings = names.map((name) => ({ file: hash, name }))
    await postJson('/trainings', { trainings, overrides: { 'train.steps': 1000 } })

    await holdClock(page)
    await page.goto(app + '#settings/runpod')
    const card = page.locator('#runpod')
    const listed = card.getByRole('list', { name: 'Trainings' }).getByRole('listitem')
    await expect(listed).toHaveCount(3)
    await expect(listed.nth(0)).toContainText('mira Waiting for a pod · 1,000 steps')

    await postJson('/runpod/pods', {
      cap_usd: 20,
      gpus: [{ id: 'NVIDIA RTX PRO 6000 Blackwell Server Edition', price: 2.69 }],
    })
    await page.reload()
    await learns(page, listed.nth(0), /Step \d+ of 1,000|Starting job|Next on the pod/)
    await learns(page, listed.nth(2), 'In line on the pod, after 2 others')
    await card.getByRole('button', { name: 'Stop orla' }).click()
    await learns(page, listed.nth(2), 'You stopped it.')
    await expect(card.getByRole('button', { name: 'Stop orla' })).toHaveCount(0)
  })
})

test('a training with buttons of its own is readable on a phone', async ({
  page,
  appWithRunPod: app,
}) => {
  const training = {
    id: 'a',
    name: 'a_training_with_quite_a_long_name',
    state: 'training',
    step: 281,
    steps: 1000,
    pictures: 20,
    excluded: 0,
    info: '',
    stopping: false,
    created: 1,
    started: 1,
    ended: null,
    why: null,
    ask: null,
    loras: 1,
    samples: 4,
    bytes: 229_218_714,
    coming: false,
    lost: false,
  }
  await page.route('**/trainings', (route) => route.fulfill({ json: [training] }))
  await page.setViewportSize({ width: 390, height: 860 })
  await page.goto(app + '#settings/runpod')
  const listed = page.getByRole('list', { name: 'Trainings' }).getByRole('listitem')
  const lines = (text: string) =>
    listed.getByText(text).evaluate((el) => el.getClientRects().length + el.scrollHeight / 24)
  // on one line each, and not a letter below the other
  expect(await lines('Step 281 of 1,000')).toBeLessThan(3)
  expect(await lines('Files · 218.6 MB')).toBeLessThan(3)
  await expect(listed.getByRole('button', { name: 'Stop' })).toBeVisible()
})
