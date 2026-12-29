// The llama-server Nektar runs, as the desktop app does: started with Nektar's presets, started
// again when a model is added, and set up in Settings' llama.cpp card.
import { readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { answerOf, lastReply } from './chat'
import { expect, test } from './fixtures'
import { addDraft, ggufFolder } from './gguf'
import { send } from './helpers'

test('a model added is given to the llama-server Nektar runs, and answers', async ({
  page,
  appStartingLlama,
}, testInfo) => {
  const folder = ggufFolder(testInfo.outputPath('gguf'))
  await page.goto(appStartingLlama + '/#models')
  await page.getByRole('button', { name: 'llama.cpp', exact: true }).click()
  await page.getByRole('button', { name: 'Add a model' }).click()
  const dialog = page.getByRole('dialog', { name: 'Add a llama.cpp model' })
  await dialog.getByRole('button', { name: 'On this computer' }).click()
  await dialog.getByLabel('Folder', { exact: true }).fill(folder)
  await dialog.getByRole('button', { name: 'Open' }).click()
  await dialog.getByLabel('Model', { exact: true }).selectOption(join(folder, 'Tiny-Coder.gguf'))
  await dialog.getByLabel('Projector').selectOption('')
  await dialog.getByRole('button', { name: 'Add model' }).click()
  await expect(dialog).toBeHidden()

  // no restart to do by hand: Nektar started the router again with the new presets
  await expect(page.locator('.notice.restart')).toHaveCount(0)
  const row = page.locator('.llama .model-row', { hasText: 'tiny-coder' })
  await row.getByRole('button', { name: /^Use / }).click()
  await send(page, 'hello')
  await expect(answerOf(lastReply(page))).toHaveText('Hello from llama')
})

test('a model that fails to load says why, as the router’s log does, and where the log is', async ({
  page,
  appStartingLlama,
}, testInfo) => {
  const folder = ggufFolder(testInfo.outputPath('gguf'))
  await page.goto(appStartingLlama + '/#models')
  await page.getByRole('button', { name: 'llama.cpp', exact: true }).click()
  await page.getByRole('button', { name: 'Add a model' }).click()
  const dialog = page.getByRole('dialog', { name: 'Add a llama.cpp model' })
  await dialog.getByRole('button', { name: 'On this computer' }).click()
  await dialog.getByLabel('Folder', { exact: true }).fill(folder)
  await dialog.getByRole('button', { name: 'Open' }).click()
  await dialog.getByLabel('Model', { exact: true }).selectOption(join(folder, 'Tiny-Coder.gguf'))
  await dialog.getByLabel('Projector').selectOption('')
  // the stand-in router can't load a model of this name: it runs out of memory
  await dialog.getByLabel('Name in the API').fill('broken')
  await dialog.getByRole('button', { name: 'Add model' }).click()
  await expect(dialog).toBeHidden()

  const row = page.locator('.llama .model-row', { hasText: 'broken' })
  await row.getByRole('button', { name: /^Use / }).click()
  await send(page, 'hello')
  const notice = lastReply(page).locator('.notice')
  await expect(notice).toContainText("llama-server couldn't load broken (exit code 1)")
  const log = testInfo.outputPath('backend', 'state', 'nektar', 'llama-server.log')
  // shown from ~ when under the home folder
  const home = process.env.HOME ?? ''
  const shown = home && log.startsWith(home + '/') ? '~' + log.slice(home.length) : log
  // each of the log's lines on a line of its own
  await expect
    .poll(() => notice.evaluate((element) => (element as HTMLElement).innerText))
    .toBe(
      "Error: llama-server couldn't load broken (exit code 1):\n" +
        'ggml_backend_cuda_buffer_type_alloc_buffer: allocating 9000.00 MiB on device 0: cudaMalloc failed: out of memory\n' +
        'alloc_tensor_range: failed to allocate CUDA0 buffer of size 9437184000\n' +
        'llama_model_load: error loading model: unable to allocate CUDA0 buffer\n' +
        `The full log is in ${shown}`,
    )
})

test('the llama.cpp card shows the router, saves its settings and starts it again', async ({
  page,
  appStartingLlama,
}, testInfo) => {
  await page.goto(appStartingLlama + '/#settings/llama-serve')
  const card = page.locator('#llama-serve')
  await expect(card.locator('.status')).toHaveText('Running, started by Nektar')
  await expect(card).toContainText(/Runs \/\S+\/target\/debug\/fake-llama-server/)
  await expect(card).toContainText('Nektar stops it when it quits')
  await expect(card).toContainText(
    'Its log, with what each model writes as it loads, is in ' +
      testInfo.outputPath('backend', 'state', 'nektar', 'llama-server.log'),
  )

  await card.getByLabel('Free a model after').fill('10')
  await card.getByLabel('Free a model after').blur()
  await expect(card.locator('.status')).toHaveText('Running, started by Nektar')
  const config = readFileSync(testInfo.outputPath('backend', 'config.toml'), 'utf8')
  expect(config).toContain('idle_minutes = 10')
  const log = () =>
    readFileSync(testInfo.outputPath('backend', 'state', 'nektar', 'llama-server.log'), 'utf8')
  await expect.poll(log).toContain('--sleep-idle-seconds 600 --load-time 0.3')

  await card.getByLabel('Extra arguments').fill('--port 9')
  await card.getByLabel('Extra arguments').blur()
  await expect(card.locator('.serve-problem')).toContainText('Nektar sets the address')
})

test('without its command, the card says so and Models points there', async ({
  page,
  appStartingLlama,
}, testInfo) => {
  await page.goto(appStartingLlama + '/#settings/llama-serve')
  const card = page.locator('#llama-serve')
  // the command is the config file's to name: Settings shows it, and where to change it
  const command = card.getByLabel('Command')
  await expect(command).toHaveValue(/\/target\/debug\/fake-llama-server$/)
  await expect(command).not.toBeEditable()
  const configFile = testInfo.outputPath('backend', 'config.toml')
  await expect(card).toContainText(
    `Set in Nektar's config file, ${configFile}, as command under [llama_server]`,
  )

  // an argument that would have llama-server run programs is the file's too
  await card.getByLabel('Extra arguments').fill('--load-time 0.3 --tools all')
  await card.getByLabel('Extra arguments').blur()
  await expect(card.locator('.serve-problem')).toContainText("--tools can't be set here")
  expect(readFileSync(configFile, 'utf8')).not.toContain('--tools')

  // changed there, a restart from Settings takes it up
  const missing = testInfo.outputPath('no-llama-server')
  writeFileSync(configFile, `[llama_server]\ncommand = "${missing}"\n`)
  await card.getByRole('button', { name: 'Restart llama-server' }).click()
  await expect(card.locator('.status')).toHaveText('Stopped with an error')
  await expect(card).toContainText(missing + " isn't a program on this computer.")

  // the rest of Nektar works, and Models says where to look
  await page.goto(appStartingLlama + '/#models')
  await page.getByRole('button', { name: 'llama.cpp', exact: true }).click()
  await expect(page.locator('.llama .notice', { hasText: "isn't a program" })).toBeVisible()
  await expect(page.getByRole('link', { name: 'Open Settings' })).toBeVisible()
})

test('the llama.cpp card is only where Nektar runs llama-server', async ({ page, app }) => {
  await page.goto(app + '/#settings')
  await expect(page.locator('.status', { hasText: 'flm serve answers' })).toBeVisible()
  await expect(page.getByRole('button', { name: 'llama.cpp', exact: true })).toHaveCount(0)
})

test('a model’s run options go into its preset, which llama-server reads at once', async ({
  page,
  appStartingLlama,
}, testInfo) => {
  const folder = ggufFolder(testInfo.outputPath('gguf'))
  const draft = addDraft(folder)
  await page.goto(appStartingLlama + '/#models')
  await page.getByRole('button', { name: 'llama.cpp', exact: true }).click()
  await page.getByRole('button', { name: 'Add a model' }).click()
  const dialog = page.getByRole('dialog', { name: 'Add a llama.cpp model' })
  await dialog.getByRole('button', { name: 'On this computer' }).click()
  await dialog.getByLabel('Folder', { exact: true }).fill(folder)
  await dialog.getByRole('button', { name: 'Open' }).click()
  await dialog.getByLabel('Draft model').selectOption(draft)
  await dialog.getByRole('button', { name: 'Add model' }).click()
  await expect(dialog).toBeHidden()

  const row = page.locator('.llama .model-row', { hasText: 'Gemma 4 26B A4B' })
  await expect(row.locator('.badge', { hasText: /^Draft$/ })).toBeVisible()
  await row.getByText('Run options').click()
  const form = row.getByRole('form', { name: 'Run options of Gemma 4 26B A4B' })
  await expect(form.getByRole('spinbutton', { name: /^Context/ })).toHaveValue('16384')
  const save = form.getByRole('button', { name: 'Save' })
  await expect(save).toBeDisabled()

  // one llama-server doesn't know is refused, with its reason
  await form.getByLabel('Extra arguments').fill('--top-z 3')
  await save.click()
  await expect(form.getByRole('alert')).toHaveText('llama-server has no option --top-z.')

  await form.getByRole('spinbutton', { name: /^Context/ }).fill('8192')
  await form.getByLabel('KV cache').selectOption('q8_0')
  await form.getByLabel('Runs on').selectOption('cpu')
  await form.getByLabel(/Speculative decoding with mtp-gemma-4-26B-A4B-it.gguf/).check()
  await form.getByLabel('Extra arguments').fill('--temp=0.6')
  await save.click()
  await expect(form).toContainText('Saved.')
  await expect(form.getByRole('alert')).toHaveCount(0)
  // as Nektar keeps them
  await expect(form.getByLabel('Extra arguments')).toHaveValue('--temp 0.6')
  await expect(save).toBeDisabled()
  await expect(row).toContainText('8,192 context · 8-bit KV cache · on the CPU')
  await expect(row.locator('.badge', { hasText: 'Drafting' })).toBeVisible()

  const presets = readFileSync(
    testInfo.outputPath('backend', 'state', 'nektar', 'llama-models.ini'),
    'utf8',
  )
  expect(presets).toContain(
    'ctx-size = 8192\ncache-type-k = q8_0\ncache-type-v = q8_0\ndevice = none\n' +
      `spec-type = draft-mtp\nspec-draft-model = ${draft}\ntemp = 0.6\n`,
  )
  // read without starting llama-server again
  const log = readFileSync(
    testInfo.outputPath('backend', 'state', 'nektar', 'llama-server.log'),
    'utf8',
  )
  expect(log.match(/started with/g)).toHaveLength(1)
})

test('the chosen llama.cpp model’s run options and sampling are both in Settings → Model', async ({
  page,
  appStartingLlama,
}, testInfo) => {
  const folder = ggufFolder(testInfo.outputPath('gguf'))
  await page.goto(appStartingLlama + '/#models')
  await page.getByRole('button', { name: 'llama.cpp', exact: true }).click()
  await page.getByRole('button', { name: 'Add a model' }).click()
  const dialog = page.getByRole('dialog', { name: 'Add a llama.cpp model' })
  await dialog.getByRole('button', { name: 'On this computer' }).click()
  await dialog.getByLabel('Folder', { exact: true }).fill(folder)
  await dialog.getByRole('button', { name: 'Open' }).click()
  await dialog.getByRole('button', { name: 'Add model' }).click()
  await expect(dialog).toBeHidden()

  await page.goto(appStartingLlama + '/#settings/model')
  const card = page.locator('#model')
  await card.getByRole('combobox').first().selectOption({ label: 'Gemma 4 26B A4B' })

  // its own temperature, said beside the one for every model
  const sampling = card.getByRole('form', { name: /Sampling/ })
  await sampling.getByRole('spinbutton', { name: /^Temperature/ }).fill('0.8')
  await sampling.getByRole('button', { name: 'Save' }).click()
  await expect(card).toContainText('Gemma 4 26B A4B uses its own, 0.8')

  // its run options, the same as in the Models view
  await expect(card.getByRole('region', { name: 'Run options for Gemma 4 26B A4B' })).toBeVisible()
  const form = card.getByRole('form', { name: 'Run options of Gemma 4 26B A4B' })
  await form.getByRole('spinbutton', { name: /^Context/ }).fill('8192')
  await form.getByRole('button', { name: 'Save' }).click()
  await expect(form).toContainText('Saved.')
  await page.goto(appStartingLlama + '/#models')
  await expect(page.locator('.llama .model-row', { hasText: 'Gemma 4 26B A4B' })).toContainText(
    '8,192 context',
  )
})
