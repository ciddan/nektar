// LoRAs a chat's model asks to train: the card the user approves them on, and the notes of how
// they go. Against the stand-in RunPod, never the real one.
import { mkdirSync, readdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { Locator, Page } from '@playwright/test'
import { strToU8, zipSync } from 'fflate'
import { FAKE_RUNPOD_KEY, FAKE_RUNPOD_TEMPLATE, podmanState } from './backend'
import { lastReply, repliesIn } from './chat'
import { fakeLoraManager } from './fake-lora-manager'
import { expect, test } from './fixtures'
import { TEXT_MODEL, openWork, send, storeRequest } from './helpers'
import { holdClock, learns } from './page-clock'

test.use({ podman: true })

/** A training set as the user's skills zip it. */
function trainingSet(name: string): Buffer {
  const template = join(import.meta.dirname, '../../crates/nektar-server/tests/ostris_config.yml')
  const config = readFileSync(template, 'utf8').replaceAll(/<\w+>/g, name)
  return Buffer.from(
    zipSync({
      'ostris_config.yml': strToU8(config),
      [`images/${name}-01.jpg`]: new Uint8Array([0xff, 0xd8, 0xff, 0xe0]),
      [`images/${name}-01.txt`]: strToU8(`${name} at sea`),
    }),
  )
}

async function attachSet(page: Page, name: string) {
  const picker = page.locator('input[type=file]:not([accept])')
  const file = { name: `${name}.zip`, mimeType: 'application/zip', buffer: trainingSet(name) }
  await picker.setInputFiles(file)
  await expect(page.locator('.cchip', { hasText: file.name })).toContainText('for code')
}

async function post(app: string, path: string, body: unknown) {
  const response = await fetch(app + path, {
    method: 'POST',
    headers: { 'X-Nektar-UI': '1', 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  })
  expect(response.status, path).toBe(200)
}

/** RunPod set up, and the sandbox, which a chat's training sets come from. */
async function readyToTrain(page: Page, app: string) {
  await holdClock(page)
  writeFileSync(join(podmanState(test.info().outputPath('backend')), 'image'), '')
  await storeRequest(app, '/settings', 'PUT', { model: TEXT_MODEL, advancedTools: true })
  await post(app, '/runpod/settings', { template: FAKE_RUNPOD_TEMPLATE, key: FAKE_RUNPOD_KEY })
}

test.describe('a training that goes on for longer than the test', () => {
  test.use({ trainingLooks: 1000 })

  test('a chat asks to train a LoRA, the user approves it, and is told how to connect', async ({
    page,
    appWithRunPod: app,
    flm,
  }) => {
    await readyToTrain(page, app)
    flm.trainCalls = [
      { jobs: [{ dataset: '/work/in/mira.zip' }], overrides: { 'train.steps': 1000 } },
    ]
    await page.goto(app)
    await attachSet(page, 'mira')
    await send(page, 'Train this one, please.')

    const card = page.getByRole('article', { name: 'Training mira' })
    await expect(card).toContainText('Waiting for you')
    await expect(card).toContainText('Waits for your approval · 1,000 steps')
    await expect(card).toContainText('Pictures: 1 for mira')
    await expect(card).toContainText('train.steps 1000')
    await openWork(lastReply(page))
    await expect(page.locator('.wstep').first()).toContainText('Asks to train mira')

    // what it may cost is the user's to say
    const cap = card.getByLabel('It may cost')
    await expect(cap).toHaveValue('50')
    await expect(card).toContainText('The RunPod account has $42.18 left, which is less.')
    await cap.fill('20')
    await expect(card).not.toContainText('which is less')
    await expect(card).toContainText('Nektar fetches the checkpoints and their sample pictures')
    await card.getByLabel('GPU').selectOption({ label: 'RTX PRO 6000 · $2.69 an hour · few free' })
    await expect(card).toContainText('$2.69 an hour, so it ends after 7.4 hours at the latest.')
    await expect(card).toContainText("isn't known yet")
    await card.getByRole('button', { name: 'Rent and train' }).click()
    await expect(card).toContainText('Under way')

    // once AI Toolkit answers: the note, with its password, and the model's answer to it
    const note = page.getByRole('note')
    await learns(page, note, 'The pod is up')
    await expect(note.getByRole('link', { name: 'AI Toolkit' })).toHaveAttribute(
      'href',
      /\/proxy\/fakepod1$/,
    )
    const password = await note.locator('code').textContent()
    expect(password).toMatch(/^[0-9a-f]{32,}$/)
    await expect(repliesIn(page)).toHaveCount(2)
    await expect(lastReply(page)).toContainText('Hello there!')
    // the model was told both, to print them
    const told = flm.requests.map((r) => JSON.stringify(r.messages.at(-1))).join('\n')
    expect(told).toContain(password)

    // the pod on the card, which may cost more when the user says so
    const pod = card.getByTestId('rental')
    await expect(pod).toContainText('of at most $20.00')
    await pod.getByRole('button', { name: 'Raise the cap…' }).click()
    await pod.getByLabel('Let it cost up to').fill('45')
    await pod.getByRole('button', { name: 'Raise the cap', exact: true }).click()
    await expect(pod).toContainText('of at most $45.00')

    // and all of it is there on a new visit
    await page.reload()
    await expect(note).toContainText('The pod is up')
    await expect(card.getByTestId('rental')).toContainText('of at most $45.00')
    await note.getByRole('button', { name: 'Go to it' }).click()

    // two more join it without asking: each has its place in line
    flm.trainCalls = [
      {
        jobs: [{ dataset: '/work/in/nova.zip' }, { dataset: '/work/in/orla.zip' }],
        overrides: { 'train.steps': 1000 },
      },
    ]
    await attachSet(page, 'nova')
    await attachSet(page, 'orla')
    await send(page, 'Add these to the pod, please.')
    const joined = page.getByRole('article', { name: 'Training nova, orla' })
    await expect(joined).toContainText(
      'Added to the pod you approved, without asking: they fit under',
    )
    const second = joined.getByRole('list', { name: 'Trainings' }).getByRole('listitem').last()
    await learns(page, second, 'orla In line on the pod, after 2 others · 1,000 steps')

    await card.getByRole('button', { name: 'End', exact: true }).click()
    await card.getByRole('button', { name: 'End the pod' }).click()
    await learns(page, page.getByRole('note').last(), 'The pod is over, and cost about')
    await expect(note.first()).toContainText('That pod is over.')
    await expect(second).toContainText('Waiting for a pod')
  })
})

/** Saves two checkpoints of mira to ComfyUI, then gives one another preview. */
async function savesToComfy(page: Page, app: string, made: Locator) {
  const loras = test.info().outputPath('loras')
  mkdirSync(join(loras, 'krea 2'), { recursive: true })
  writeFileSync(join(loras, 'krea 2/mira-750.safetensors'), 'another')
  const manager = await fakeLoraManager(loras)
  try {
    const save = made.getByRole('button', { name: 'Save to ComfyUI…' })
    await expect(save).toBeDisabled()
    await made.getByLabel('Keep Step 500').check()
    await made.getByLabel('Keep Step 750').check()
    // without a ComfyUI there is nowhere to
    await save.click()
    const form = made.getByRole('group', { name: 'Save mira to ComfyUI' })
    await expect(form.getByRole('alert')).toContainText("ComfyUI's address isn't set in Settings")
    await expect(form.getByRole('button', { name: 'Save 2 LoRAs' })).toBeDisabled()
    await form.getByRole('button', { name: 'Cancel' }).click()
    await post(app, '/llama/serve/settings', { comfyui: manager.url })

    await save.click()
    await expect(form.getByLabel('Step 500 its name')).toHaveValue('mira-500')
    await expect(form.getByLabel('Step 750 its name')).toHaveValue('mira-750')
    const previews = form.getByRole('radiogroup', { name: 'Preview of step 750' })
    await expect(previews.getByRole('radio').nth(1)).toBeChecked()
    await previews.getByRole('radio', { name: 'None' }).check({ force: true })
    // its name is taken in that folder: the first is saved, and the other stays to be named
    await form.getByLabel('Subfolder').fill('krea 2')
    await form.getByRole('button', { name: 'Save 2 LoRAs' }).click()
    await expect(form.getByRole('alert')).toContainText('already has mira-750.safetensors')
    await expect(made.getByRole('region', { name: 'Step 500' })).toContainText('in ComfyUI')
    await expect(form.getByRole('radiogroup')).toHaveCount(1)
    await form.getByLabel('Step 750 its name').fill('mira')
    await form.getByRole('button', { name: 'Save', exact: true }).click()
    await expect(form).toHaveCount(0)
    await expect(made.getByText('in ComfyUI', { exact: true })).toHaveCount(2)
    expect(readdirSync(join(loras, 'krea 2')).toSorted()).toEqual([
      'mira-500.jpg',
      'mira-500.safetensors',
      'mira-750.safetensors',
      'mira.safetensors',
    ])
    expect(manager.told[1]).toMatchObject({
      base_model: 'Krea 2',
      civitai: { trainedWords: ['mira'] },
    })

    await made.getByRole('button', { name: 'Change the preview…' }).click()
    await form.getByRole('button', { name: 'Use as its preview' }).last().click()
    await expect(form.getByRole('status')).toContainText('has the new preview of mira.')
    expect(manager.previews).toBe(1)
    await form.getByRole('button', { name: 'Close' }).click()
  } finally {
    manager.close()
  }
}

test.describe('a training that is soon done', () => {
  test.use({ trainingLooks: 1 })

  test('what a training made is shown side by side, and the user keeps what they like', async ({
    page,
    appWithRunPod: app,
    flm,
  }) => {
    await readyToTrain(page, app)
    flm.trainCalls = [
      { jobs: [{ dataset: '/work/in/mira.zip' }], overrides: { 'train.steps': 1000 } },
    ]
    await page.goto(app)
    await attachSet(page, 'mira')
    await send(page, 'Train this one, please.')
    const card = page.getByRole('article', { name: 'Training mira' })
    await card.getByRole('button', { name: 'Rent and train' }).click()

    const note = page.getByRole('note').filter({ hasText: 'mira is trained' })
    await learns(page, note, 'mira is trained')
    await expect(note).toBeVisible()
    const made = note.getByRole('group', { name: 'What mira made' })
    const steps = made.getByRole('region')
    await expect(steps).toHaveCount(5)
    await expect(steps.first()).toContainText('Before')
    await expect(steps.last()).toContainText('Step 1,000')
    // the pictures are there, each with its prompt, and larger on a click
    const picture = steps.nth(3).getByRole('button').first()
    await expect(picture.locator('img')).toHaveJSProperty('complete', true)
    expect(await picture.locator('img').evaluate((i: HTMLImageElement) => i.naturalWidth)).toBe(96)
    await picture.click()
    await expect(page.locator('.lightbox')).toContainText('Step 750 · mira')
    await page.keyboard.press('Escape')

    const saving = page.waitForEvent('download')
    await made.getByRole('link', { name: 'Save the LoRA of step 750' }).click()
    expect((await saving).suggestedFilename()).toBe('mira_000000750.safetensors')

    await savesToComfy(page, app, made)

    await made.getByLabel('Keep Step 500').uncheck()
    await made.getByRole('button', { name: 'Delete the other 3…' }).click()
    await expect(made).toContainText('there is no other copy')
    await made.getByRole('button', { name: 'Delete', exact: true }).click()
    await expect(steps).toHaveCount(2)

    // asked how it looks, the model puts samples in its reply
    flm.sampleCalls = [{ name: 'mira', steps: [0], prompt: 2 }]
    await send(page, 'How did mira look at first?')
    const reply = lastReply(page)
    await expect(reply.locator('.outfiles img')).toHaveCount(1)
    await openWork(reply)
    await expect(reply).toContainText('Gets samples of mira')
    await expect(reply).toContainText('before the training')

    // the card lists it with what is left
    await card.getByRole('button', { name: 'Files of mira' }).click()
    await expect(card.getByRole('region')).toHaveCount(2)
  })
})

test.describe('a training that is a while at its checkpoints', () => {
  // a quarter done after 2.5 seconds, and all of it only after 10
  test.use({ trainingLooks: 100 })

  test('a note at a checkpoint shows its samples, and nothing to choose from', async ({
    page,
    appWithRunPod: app,
    flm,
  }) => {
    await readyToTrain(page, app)
    flm.trainCalls = [{ jobs: [{ dataset: '/work/in/mira.zip' }] }]
    await page.goto(app)
    await attachSet(page, 'mira')
    await send(page, 'Train this one, please.')
    const card = page.getByRole('article', { name: 'Training mira' })
    await card.getByRole('button', { name: 'Rent and train' }).click()

    const note = page.getByRole('note').filter({ hasText: 'mira is at step' }).first()
    await learns(page, note, 'mira is at step')
    await expect(note).toBeVisible()
    const shown = note.getByRole('region')
    await expect(shown).toHaveCount(1)
    await expect(shown).toContainText(/Step (250|500|750)/)
    await expect(shown.getByRole('button').first().locator('img')).toHaveJSProperty(
      'complete',
      true,
    )
    await expect(note.getByRole('checkbox')).toHaveCount(0)
    await expect(note.getByRole('button', { name: /Delete/ })).toHaveCount(0)
    await expect(note.getByRole('button', { name: 'Save to ComfyUI…' })).toBeVisible()
    // on a phone too, all of them without scrolling sideways
    await page.setViewportSize({ width: 390, height: 844 })
    const over = (el: Element) => el.parentElement!.scrollWidth - el.parentElement!.clientWidth
    await expect.poll(() => shown.evaluate(over)).toBe(0)
  })
})

test("a training the user doesn't want isn't trained", async ({
  page,
  appWithRunPod: app,
  flm,
}) => {
  await readyToTrain(page, app)
  flm.trainCalls = [{ jobs: [{ dataset: '/work/in/nova.zip' }] }]
  await page.goto(app)
  await attachSet(page, 'nova')
  await send(page, 'Is this one ready?')
  const card = page.getByRole('article', { name: 'Training nova' })
  await card.getByRole('button', { name: "Don't train" }).click()
  await expect(card).toContainText("You didn't approve it.")
  await expect(card).toContainText('Over')
  await expect(card.getByRole('button')).toHaveCount(0)
})
