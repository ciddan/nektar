// Settings' "Running code" builds the sandbox when it is on and the image isn't
// there, and shows the build as it goes. The server's podman is the stand-in
// (crates/nektar-server/tests/fake-podman), whose state the tests set.
import { execFileSync } from 'node:child_process'
import { writeFileSync, rmSync } from 'node:fs'
import { readFile } from 'node:fs/promises'
import { join } from 'node:path'
import { lastReply, questionsIn, stepCode, stepOutput, stepResults, stepTitle } from './chat'
import { expect, test } from './fixtures'
import { podmanState } from './backend'
import {
  TEXT_MODEL,
  VISION_MODEL,
  openConversation,
  openWork,
  png,
  seedConversations,
  send,
  storeRequest,
} from './helpers'
import { repliesSaved } from './saved'

test.use({ podman: true })

/** the stand-in podman's state, for the backend the `app` fixture started */
const state = (name: string) => join(podmanState(test.info().outputPath('backend')), name)

test('running code is on by default: Settings builds the sandbox, and says what it has', async ({
  page,
  app,
}) => {
  writeFileSync(state('build-seconds'), '2')
  await page.goto(app + '/#settings/advanced-tools')
  const card = page.locator('#advanced-tools')
  await expect(card.getByRole('switch', { name: 'Turn off running code' })).toBeChecked()
  await expect(card.locator('.status')).toHaveText('Building the sandbox…')
  await expect(card.getByLabel("The build's output")).toContainText('STEP 1/8')

  await expect(card.locator('.status')).toHaveText('The sandbox is ready', { timeout: 10_000 })
  await expect(card.getByLabel("The build's output")).toHaveCount(0)
  await card.getByText('What the sandbox has').click()
  await expect(card.locator('.inventory pre')).toContainText('Python 3.13 (fake), with Pillow.')
})

test('a build that fails says why, and can be tried again', async ({ page, app }) => {
  writeFileSync(state('fail-build'), '')
  await page.goto(app + '/#settings/advanced-tools')
  const card = page.locator('#advanced-tools')

  await expect(card.locator('.status')).toHaveText('The build failed')
  await expect(card.getByLabel("The build's output")).toContainText('the fake build fails')

  rmSync(state('fail-build'))
  await card.getByRole('button', { name: 'Build again' }).click()
  await expect(card.locator('.status')).toHaveText('The sandbox is ready')
  await expect(card.getByRole('button', { name: 'Build again' })).toHaveCount(0)
})

test("turned off, the sandbox isn't built until it is turned on again", async ({ page, app }) => {
  writeFileSync(state('build-seconds'), '1')
  await storeRequest(app, '/settings', 'PUT', { model: TEXT_MODEL, advancedTools: false })
  await page.goto(app + '/#settings/advanced-tools')
  const card = page.locator('#advanced-tools')
  await expect(card.locator('.status')).toHaveText('Not built yet')
  await expect(card).toContainText('downloads about 300 MB and takes about 1 GB on disk')
  await card.getByRole('switch', { name: 'Turn on running code' }).click()
  await expect(card.locator('.status')).toHaveText('Building the sandbox…')
  await expect(card.locator('.status')).toHaveText('The sandbox is ready', { timeout: 10_000 })
})

/** The sandbox built, and Running code on. */
async function sandboxOn(app: string) {
  writeFileSync(state('image'), '')
  await storeRequest(app, '/settings', 'PUT', { model: TEXT_MODEL, advancedTools: true })
}

test('code the model runs shows with what it printed, and the files it wrote can be saved', async ({
  page,
  app,
  flm,
}) => {
  await sandboxOn(app)
  const picture = png(6, 4)
  const code = [
    'import base64',
    `open('out/dot.png', 'wb').write(base64.b64decode('${picture.toString('base64')}'))`,
    "open('out/sums.csv', 'w').write('a,b\\n1,2\\n')",
    "print('Wrote 2 files.')",
  ].join('\n')
  flm.runCall = { language: 'python', code }
  await page.goto(app)
  await send(page, 'Draw a dot.')

  const reply = lastReply(page)
  const step = reply.locator('details.run')
  await expect(step.locator('summary')).toContainText('Ran Python')
  await expect(stepResults(step)).toHaveText(['exit 0', '2 files'])
  await expect(step).not.toHaveClass(/is-err/)
  await expect(reply).toContainText('Hello there!')
  await openWork(reply)
  // closed, then open: the code and what it printed
  await expect(step.locator('.codeblock')).toHaveCount(2)
  await expect(stepCode(step)).toBeHidden()
  await step.locator('summary').click()
  await expect(stepCode(step)).toContainText("open('out/sums.csv', 'w')")
  await expect(stepOutput(step)).toContainText('Wrote 2 files.')

  // the picture shown, and each file saved as it was written
  await expect(reply.locator('.outpic img')).toHaveJSProperty('naturalWidth', 6)
  const chips = reply.locator('.outchip')
  await expect(chips.locator('span')).toHaveText(['dot.png', 'sums.csv'])
  await expect(chips.last().locator('small')).toHaveText('8 B')
  for (const [name, bytes] of [
    ['dot.png', picture],
    ['sums.csv', Buffer.from('a,b\n1,2\n')],
  ] as const) {
    const download = page.waitForEvent('download')
    await chips.filter({ hasText: name }).click()
    expect((await download).suggestedFilename()).toBe(name)
    expect(await readFile(await (await download).path())).toEqual(bytes)
  }

  // an export has the step, and names the files
  await page.getByTitle('Export the conversation').click()
  const exporting = page.waitForEvent('download')
  await page.getByRole('button', { name: 'JSON (.json)' }).click()
  const exported = JSON.parse(await readFile(await (await exporting).path(), 'utf8'))
  expect(exported.messages[1].steps[0]).toMatchObject({
    kind: 'run',
    code,
    exit: 0,
    stdout: 'Wrote 2 files.\n',
    files: ['dot.png', 'sums.csv'],
  })
  expect(exported.messages[1].files.map((f: { name: string }) => f.name)).toEqual([
    'dot.png',
    'sums.csv',
  ])

  // through a reload, as saved
  await repliesSaved(app, 'Draw a dot.')
  await page.reload()
  await openConversation(page, 'Draw a dot.')
  await expect(stepResults(lastReply(page).locator('details.run'))).toHaveText([
    'exit 0',
    '2 files',
  ])
  await expect(lastReply(page).locator('.outchip')).toHaveCount(2)
})

test('a picture the model looks at is a step of the reply, not one of its pictures', async ({
  page,
  app,
  flm,
}) => {
  writeFileSync(state('image'), '')
  await storeRequest(app, '/settings', 'PUT', { model: VISION_MODEL, advancedTools: true })
  // wider than the model is shown a picture: it sees it scaled
  const crop = png(1600, 10)
  flm.runCall = {
    language: 'bash',
    code: `echo ${crop.toString('base64')} | base64 -d > out/crop.png`,
  }
  flm.viewCall = { path: '/work/out/crop.png' }
  await page.goto(app)
  await send(page, 'Crop it.')

  const reply = lastReply(page)
  await expect(reply).toContainText('Hello there!')
  const step = reply.locator('.wstep.view')
  await expect(stepTitle(step)).toHaveText('Looked at crop.png')
  await expect(step.locator('small')).toHaveText('1600×10, seen at 1280×8')
  await expect(step).toHaveAttribute('title', '/work/out/crop.png: shown to the model alone')
  // the reply's pictures are what the code wrote, once: the look added none
  await expect(reply.locator('.outpic')).toHaveCount(1)
  await expect(reply.locator('.outchip span')).toHaveText(['crop.png'])

  // the model saw it after the round's results, in a message of Nektar's
  const looked = flm.requests.at(-1)?.messages.at(-1)
  expect(looked?.role).toBe('user')
  expect(JSON.stringify(looked?.content)).toContain('the pictures your view_image calls asked for')

  await openWork(reply)
  // the step's picture, larger, is the one the model looked at
  await step.getByRole('button', { name: 'Show what the model saw' }).click()
  const lightbox = page.locator('dialog.lightbox')
  await expect(lightbox.locator('img')).toHaveJSProperty('naturalWidth', 1600)
  await lightbox.getByRole('button', { name: 'Close' }).click()
  await expect(lightbox).toHaveCount(0)

  // through a reload, as saved
  await repliesSaved(app, 'Crop it.')
  await page.reload()
  await openConversation(page, 'Crop it.')
  await expect(lastReply(page).locator('.wstep.view small')).toHaveText('1600×10, seen at 1280×8')
})

test("a picture the model couldn't look at says why, in red", async ({ page, app, flm }) => {
  writeFileSync(state('image'), '')
  await storeRequest(app, '/settings', 'PUT', { model: VISION_MODEL, advancedTools: true })
  flm.runCall = { language: 'bash', code: 'echo plain > out/notes.txt' }
  flm.viewCall = { path: '/work/out/notes.txt' }
  await page.goto(app)
  await send(page, 'Look at it.')

  const step = lastReply(page).locator('.wstep.view')
  await expect(step).toHaveClass(/is-err/)
  await expect(stepTitle(step)).toHaveText("Couldn't look at notes.txt")
  await expect(step.locator('small')).toContainText("It isn't a picture view_image can read")
  await expect(step.getByRole('button')).toHaveCount(0)
})

test('code that fails shows red, with its errors', async ({ page, app, flm }) => {
  await sandboxOn(app)
  flm.runCall = { language: 'bash', code: 'echo "no such file" >&2; exit 3' }
  await page.goto(app)
  await send(page, 'Try it.')

  const step = lastReply(page).locator('details.run')
  await expect(step).toHaveClass(/is-err/)
  await expect(step.locator('summary')).toContainText('Ran a shell script')
  await expect(stepResults(step)).toHaveText('exit 3')
  await openWork(lastReply(page))
  await step.locator('summary').click()
  const errors = step.locator('.errors .codeblock')
  await expect(errors).toContainText('errors')
  await expect(errors).toContainText('no such file')
  await expect(lastReply(page).locator('.outchip')).toHaveCount(0)
})

test('a file the page cannot read is attached for code: the model is sent its name only', async ({
  page,
  app,
  flm,
}) => {
  await sandboxOn(app)
  // the start of a zip: binary, so the page can't read it as a document
  const archive = Buffer.concat([Buffer.from('PK\x03\x04'), Buffer.alloc(26)])
  flm.runCall = { language: 'bash', code: 'wc -c < in/data.zip' }
  await page.goto(app)
  // with the sandbox on, the picker takes any file
  const picker = page.locator('input[type=file]:not([accept])')
  await picker.setInputFiles({ name: 'data.zip', mimeType: 'application/zip', buffer: archive })
  await expect(page.locator('.cchip', { hasText: 'data.zip' })).toContainText('for code · 30 B')
  await send(page, 'Unpack it.')

  // the code finds it in /work/in, as it was attached
  const step = lastReply(page).locator('details.run')
  await openWork(lastReply(page))
  await step.locator('summary').click()
  await expect(stepOutput(step)).toContainText('30')

  // the model is told where it is, and given no document for it
  const question = flm.requests[0]?.messages.at(-1)?.content
  expect(question).toBe('Unpack it.\n\n(In /work/in: data.zip.)')
  // the message offers it to save again
  await expect(questionsIn(page).locator('.msgdoc--save')).toHaveText(['data.zip'])
})

test('a repository the server could not clone says why, in red', async ({ page, app, flm }) => {
  await sandboxOn(app)
  // refused before anything is asked of the network
  flm.cloneCall = { url: 'https://example.com/me/tools' }
  await page.goto(app)
  await send(page, 'Read my tools.')

  const reply = lastReply(page)
  const step = reply.locator('.wstep', { hasText: "Couldn't clone" })
  await expect(step).toHaveClass(/is-err/)
  await expect(step.locator('b')).toHaveText('https://example.com/me/tools')
  await expect(step.locator('small')).toContainText(
    "example.com isn't a host repositories can be cloned from",
  )
  await expect(reply).toContainText('Hello there!')
  // and the model was told why
  const told = flm.requests.findLast((r) => r.messages.at(-1)?.role === 'tool')
  expect(told?.messages.at(-1)?.content).toMatch(/^Error: example\.com isn't a host/)
})

test('a repository cloned shows where it is, at what commit and how large', async ({
  page,
  app,
}) => {
  await seedConversations(app, [
    {
      id: 'cloned',
      title: 'Cloned',
      created: 1,
      messages: [
        { role: 'user', content: 'Read my tools.' },
        {
          role: 'assistant',
          content: 'It has a README.',
          steps: [
            {
              kind: 'clone',
              url: 'https://github.com/me/tools',
              repo: 'me/tools',
              ref: 'v1',
              state: 'ok',
              path: '/work/in/repos/tools',
              commit: 'abc1234def5678',
              size: 4_404_019,
            },
          ],
        },
      ],
    },
  ])
  await page.goto(app)
  await openConversation(page, 'Cloned')
  const step = lastReply(page).locator('.wstep', { hasText: 'Cloned' })
  await expect(step).toHaveClass(/is-ok/)
  await expect(stepTitle(step)).toHaveText('Cloned me/tools (v1)')
  await expect(step.locator('small')).toHaveText('at abc1234, 4.2 MB')
  await expect(step).toHaveAttribute('title', '/work/in/repos/tools, at abc1234def5678')
})

test('a clone or a run the user stopped, and an empty repository, say so', async ({
  page,
  app,
}) => {
  await seedConversations(app, [
    {
      id: 'stopped',
      title: 'Stopped',
      created: 1,
      messages: [
        { role: 'user', content: 'Clone them.' },
        {
          role: 'assistant',
          content: '',
          finish: 'aborted',
          steps: [
            {
              kind: 'clone',
              url: 'https://github.com/me/void',
              repo: 'me/void',
              state: 'ok',
              path: '/work/in/repos/void',
              size: 900,
            },
            { kind: 'clone', url: 'https://github.com/me/big', repo: 'me/big', state: 'stopped' },
            { kind: 'run', language: 'bash', code: 'sleep 99', state: 'stopped' },
          ],
        },
      ],
    },
  ])
  await page.goto(app)
  await openConversation(page, 'Stopped')
  const reply = lastReply(page)
  const empty = reply.locator('.wstep', { hasText: 'me/void' })
  await expect(empty.locator('small')).toHaveText('empty, no commits')
  await expect(empty).toHaveAttribute('title', '/work/in/repos/void')
  const clone = reply.locator('.wstep', { hasText: 'me/big' })
  await expect(stepTitle(clone)).toHaveText('Stopped cloning me/big')
  await expect(clone.locator('small')).toHaveText('stopped by you')
  await expect(clone.locator('.dots')).toHaveCount(0)
  const run = reply.locator('details.run')
  await expect(stepResults(run)).toHaveText('stopped')
  await expect(run.locator('.dots')).toHaveCount(0)
})

test("the user's own git hosts are kept, one a line", async ({ page, app }) => {
  await page.goto(app + '/#settings/advanced-tools')
  const hosts = page.locator('#advanced-tools').getByLabel('Your own git hosts')
  await hosts.fill(
    'https://git.example.lan/\n192.168.1.10:3000, nas.tail1234.ts.net\n\ngit.example.lan',
  )
  await hosts.blur()
  await expect(hosts).toHaveValue('git.example.lan\n192.168.1.10:3000\nnas.tail1234.ts.net')
  await expect
    .poll(async () => (await (await storeRequest(app, '/settings')).json()).gitHosts)
    .toEqual(['git.example.lan', '192.168.1.10:3000', 'nas.tail1234.ts.net'])
  await page.reload()
  await expect(hosts).toHaveValue('git.example.lan\n192.168.1.10:3000\nnas.tail1234.ts.net')

  // an entry that could never match is kept as written, and said to be one beside the field
  const card = page.locator('#advanced-tools')
  await expect(card.locator('.problem')).toHaveCount(0)
  await hosts.fill('*.lan\nhttp://git.example.lan\ngit.example.lan')
  await hosts.blur()
  await expect(card.locator('.problem')).toHaveText([
    "*.lan won't match: wildcards aren't supported: list each host on its own.",
    "http://git.example.lan won't match: only https is cloned: write the host alone, without http://.",
  ])
})

test('how large a repository the model clones may be is kept within bounds', async ({
  page,
  app,
}) => {
  await page.goto(app + '/#settings/advanced-tools')
  const size = page.locator('#advanced-tools').getByLabel('Repository a clone may be')
  await expect(size).toHaveValue('200')

  await size.fill('100000')
  await size.blur()
  await expect(size).toHaveValue('4096')
  await size.fill('0')
  await size.blur()
  await expect(size).toHaveValue('1')
  await size.fill('750')
  await size.blur()
  await expect
    .poll(async () => (await (await storeRequest(app, '/settings')).json()).cloneMb)
    .toBe(750)
  await page.reload()
  await expect(size).toHaveValue('750')
})

test("how large a chat's packages and the download cache may be are kept within bounds", async ({
  page,
  app,
}) => {
  await page.goto(app + '/#settings/advanced-tools')
  const card = page.locator('#advanced-tools')
  const set = card.getByLabel('Packages a chat may have')
  const cache = card.getByLabel('Download cache')
  await expect(set).toHaveValue('2048')
  await expect(cache).toHaveValue('20480')

  await set.fill('100000')
  await set.blur()
  await expect(set).toHaveValue('16384')
  await cache.fill('10')
  await cache.blur()
  await expect(cache).toHaveValue('512')
  await set.fill('300')
  await set.blur()
  const stored = async () => {
    const { packagesMb, packageCacheMb } = await (await storeRequest(app, '/settings')).json()
    return { packagesMb, packageCacheMb }
  }
  await expect.poll(stored).toEqual({ packagesMb: 300, packageCacheMb: 512 })
  await page.reload()
  await expect(set).toHaveValue('300')
  await expect(cache).toHaveValue('512')
})

test('how often code runs in an answer, how much of its output the model reads, and how long and how much memory a run may take, and how many files an answer keeps, are kept within bounds', async ({
  page,
  app,
}) => {
  await page.goto(app + '/#settings/advanced-tools')
  const card = page.locator('#advanced-tools')
  const runs = card.getByLabel('Runs in one answer')
  const output = card.getByLabel('Output the model reads')
  const time = card.getByLabel('Time a run may take')
  const memory = card.getByLabel('Memory a run may use')
  const swap = card.getByLabel('Swap a run may use')
  const files = card.getByLabel('Files kept')
  const room = card.getByLabel('Room for files')
  const views = card.getByLabel('Pictures the model looks at')
  const scratch = card.getByLabel('Scratch folder')
  const tmp = card.getByLabel('Temporary folder')
  await expect(runs).toHaveValue('20')
  await expect(output).toHaveValue('40000')
  await expect(time).toHaveValue('300')
  await expect(memory).toHaveValue('2')
  await expect(swap).toHaveValue('1')
  await expect(files).toHaveValue('100')
  await expect(room).toHaveValue('50')
  await expect(views).toHaveValue('50')
  await expect(scratch).toHaveValue('200')
  await expect(tmp).toHaveValue('256')

  await runs.fill('25')
  await runs.blur()
  await output.fill('500000')
  await output.blur()
  await expect(output).toHaveValue('65536')
  await time.fill('90')
  await time.blur()
  await memory.fill('100')
  await memory.blur()
  await expect(memory).toHaveValue('32')
  await files.fill('5000')
  await files.blur()
  await expect(files).toHaveValue('1000')
  await room.fill('5000')
  await room.blur()
  await expect(room).toHaveValue('1024')
  await views.fill('80')
  await views.blur()
  await tmp.fill('1')
  await tmp.blur()
  await expect(tmp).toHaveValue('64')
  await scratch.fill('1')
  await scratch.blur()
  await expect(scratch).toHaveValue('10')
  await swap.fill('0')
  await swap.blur()
  const stored = async () => {
    const {
      codeRuns,
      codeOutput,
      codeTime,
      codeMemory,
      codeSwap,
      codeFiles,
      codeOutMb,
      codeViews,
      codeScratchMb,
      codeTmpMb,
    } = await (await storeRequest(app, '/settings')).json()
    return {
      codeRuns,
      codeOutput,
      codeTime,
      codeMemory,
      codeSwap,
      codeFiles,
      codeOutMb,
      codeViews,
      codeScratchMb,
      codeTmpMb,
    }
  }
  await expect.poll(stored).toEqual({
    codeRuns: 25,
    codeOutput: 65536,
    codeTime: 90,
    codeMemory: 32,
    codeSwap: 0,
    codeFiles: 1000,
    codeOutMb: 1024,
    codeViews: 80,
    codeScratchMb: 10,
    codeTmpMb: 64,
  })
  await page.reload()
  await expect(runs).toHaveValue('25')
  await expect(output).toHaveValue('65536')
  await expect(time).toHaveValue('90')
  await expect(memory).toHaveValue('32')
  await expect(swap).toHaveValue('0')
  await expect(files).toHaveValue('1000')
  await expect(room).toHaveValue('1024')
  await expect(views).toHaveValue('80')
  await expect(scratch).toHaveValue('10')

  await runs.fill('0')
  await runs.blur()
  await expect(runs).toHaveValue('1')
  await time.fill('1')
  await time.blur()
  await expect(time).toHaveValue('5')
  await files.fill('0')
  await files.blur()
  await expect(files).toHaveValue('1')
  await room.fill('1')
  await room.blur()
  await expect(room).toHaveValue('10')
  await views.fill('9999')
  await views.blur()
  await expect(views).toHaveValue('500')
  await tmp.fill('9999')
  await tmp.blur()
  await expect(tmp).toHaveValue('4096')
  await swap.fill('99')
  await swap.blur()
  await expect(swap).toHaveValue('32')
  await expect.poll(stored).toEqual({
    codeRuns: 1,
    codeOutput: 65536,
    codeTime: 5,
    codeMemory: 32,
    codeSwap: 32,
    codeFiles: 1,
    codeOutMb: 10,
    codeViews: 500,
    codeScratchMb: 10,
    codeTmpMb: 4096,
  })
})

test('how large a file the model downloads may be, how long it may take, and how many an answer may download, are kept within bounds', async ({
  page,
  app,
}) => {
  await page.goto(app + '/#settings/advanced-tools')
  const card = page.locator('#advanced-tools')
  const size = card.getByLabel('File a download may be')
  const time = card.getByLabel('Time a download may take')
  const count = card.getByLabel('Downloads in one answer')
  await expect(size).toHaveValue('50')
  await expect(time).toHaveValue('60')
  await expect(count).toHaveValue('10')

  await size.fill('5000')
  await size.blur()
  await expect(size).toHaveValue('1024')
  await time.fill('2')
  await time.blur()
  await expect(time).toHaveValue('5')
  await count.fill('3')
  await count.blur()
  const stored = async () => {
    const { downloadMb, downloadTime, downloads } = await (
      await storeRequest(app, '/settings')
    ).json()
    return { downloadMb, downloadTime, downloads }
  }
  await expect.poll(stored).toEqual({ downloadMb: 1024, downloadTime: 5, downloads: 3 })
  await page.reload()
  await expect(size).toHaveValue('1024')
  await expect(count).toHaveValue('3')
})

/** a run step that ended well, as saved */
const ranStep = (language: string, code: string) => ({
  kind: 'run',
  language,
  code,
  state: 'ok',
  exit: 0,
  stdout: '42\n',
  stderr: '',
})

test('code run with Node, bun or Deno names its runtime, and TypeScript as such', async ({
  page,
  app,
}) => {
  await seedConversations(app, [
    {
      id: 'scripts',
      title: 'Scripts',
      created: 1,
      messages: [
        { role: 'user', content: 'Count.' },
        {
          role: 'assistant',
          content: 'Forty-two.',
          steps: [
            ranStep('node', 'console.log(6 * 7)'),
            ranStep('deno', 'const n: number = 6 * 7\nconsole.log(n)'),
            ranStep('bun', 'interface A { n: number }\nconsole.log(42)'),
          ],
        },
      ],
    },
  ])
  await page.goto(app)
  await openConversation(page, 'Scripts')
  const steps = lastReply(page).locator('details.run summary > span:not(.dots)')
  await expect(steps).toHaveText([
    'Ran JavaScript with Node',
    'Ran TypeScript with Deno',
    'Ran TypeScript with bun',
  ])
  await openWork(lastReply(page))
  const deno = lastReply(page).locator('details.run').nth(1)
  await deno.locator('summary').click()
  await expect(deno.locator('.codehead span').first()).toHaveText('typescript')
})

/** whether this machine has uv, which the stand-in podman installs Python packages with */
function hasUv() {
  try {
    execFileSync('uv', ['--version'], { stdio: 'ignore' })
    return true
  } catch {
    return false
  }
}

test('packages the model installs show how many, for what, and what was left out', async ({
  page,
  app,
}) => {
  await seedConversations(app, [
    {
      id: 'installed',
      title: 'Installed',
      created: 1,
      messages: [
        { role: 'user', content: 'Test my tools.' },
        {
          role: 'assistant',
          content: 'The tests pass.',
          steps: [
            {
              kind: 'install',
              manifest: '/work/in/repos/tools/package.json',
              language: 'node',
              for: 'tools',
              installer: 'pnpm',
              state: 'ok',
              dropped: [['evil: github:me/evil', 'a git repository']],
              lock: 'pnpm-lock.yaml was left out: it names a package that was',
              // twice, as a reply saved before the server listed each once may have it
              installed: [
                ['vitest', '4.1.0'],
                ['vitest', '4.1.0'],
              ],
              count: 42,
              size: 18_874_368,
              path: '/work/node_modules',
            },
            {
              kind: 'install',
              packages: ['nektar-sdist-only'],
              language: 'python',
              installer: 'uv',
              state: 'err',
              err: "uv couldn't install the packages (exit code 2).",
              output: 'nektar-sdist-only has no wheel, and nothing is built here',
            },
            {
              kind: 'install',
              packages: ['jsr:@std/path'],
              language: 'deno',
              installer: 'deno',
              state: 'stopped',
            },
          ],
        },
      ],
    },
  ])
  await page.goto(app)
  await openConversation(page, 'Installed')
  const steps = lastReply(page).locator('details.install')
  await expect(steps).toHaveCount(3)

  await openWork(lastReply(page))
  const ok = steps.nth(0)
  await expect(ok).toHaveClass(/is-ok/)
  await expect(ok.locator('summary')).toContainText('Installed 42 npm packages for tools')
  await expect(stepResults(ok).first()).toHaveText('18.0 MB')
  await expect(ok.locator('.left-out')).toHaveText('1 left out')
  await ok.locator('summary').click()
  await expect(ok.locator('.installed li')).toHaveText(['vitest 4.1.0', 'vitest 4.1.0'])
  await expect(ok).toContainText('The code finds them in /work/node_modules, installed with pnpm.')
  await expect(ok.locator('.dropped')).toHaveText('evil: github:me/evil: a git repository')
  await expect(ok).toContainText('The lockfile pnpm-lock.yaml was left out')

  const failed = steps.nth(1)
  await expect(failed).toHaveClass(/is-err/)
  await expect(failed.locator('summary')).toContainText("Couldn't install nektar-sdist-only")
  await failed.locator('summary').click()
  await expect(failed.locator('.why')).toHaveText("uv couldn't install the packages (exit code 2).")
  await expect(failed.locator('.errors')).toContainText('has no wheel')

  const stopped = steps.nth(2)
  await expect(stopped.locator('summary')).toContainText('Stopped installing jsr:@std/path')
  await expect(stepResults(stopped)).toHaveText('stopped by you')
})

test('packages installed while the model answers come from the registry, and it is told where', async ({
  page,
  appWithRegistry: app,
  flm,
}) => {
  test.skip(!hasUv(), 'the stand-in podman installs Python packages with uv')
  await sandboxOn(app)
  flm.installCall = { packages: ['nektar-hello==1.0'], language: 'python' }
  await page.goto(app)
  await send(page, 'Say hello in Python.')

  const step = lastReply(page).locator('details.install')
  await expect(step).toHaveClass(/is-ok/, { timeout: 20_000 })
  await expect(step.locator('summary')).toContainText('Installed 1 Python package')
  await openWork(lastReply(page))
  await step.locator('summary').click()
  await expect(step.locator('.installed')).toHaveText('nektar-hello 1.0')
  await expect(step).toContainText(
    'The code finds them in /work/python-packages, installed with uv.',
  )
  await expect(lastReply(page)).toContainText('Hello there!')

  // and the model was told what it has, and where
  const told = flm.requests.findLast((r) => r.messages.at(-1)?.role === 'tool')
  expect(told?.messages.at(-1)?.content).toMatch(/^Installed 1 package with uv/)
  expect(told?.messages.at(-1)?.content).toContain('/work/python-packages')
})

test('packages the registry does not have say why, in red', async ({
  page,
  appWithRegistry: app,
  flm,
}) => {
  test.skip(!hasUv(), 'the stand-in podman installs Python packages with uv')
  await sandboxOn(app)
  flm.installCall = { packages: ['nektar-nowhere'], language: 'python' }
  await page.goto(app)
  await send(page, 'Use nektar-nowhere.')

  const step = lastReply(page).locator('details.install')
  await expect(step).toHaveClass(/is-err/, { timeout: 20_000 })
  await expect(step.locator('summary')).toContainText("Couldn't install nektar-nowhere")
  await openWork(lastReply(page))
  await step.locator('summary').click()
  await expect(step.locator('.why')).toContainText("uv couldn't install the packages")
  await expect(step.locator('.errors')).toContainText('nektar-nowhere')
  await expect(lastReply(page)).toContainText('Hello there!')
})

test('a file the server could not download says why, in red', async ({ page, app, flm }) => {
  await sandboxOn(app)
  // this machine: refused, as the pages the model opens are
  flm.downloadCall = { url: 'http://127.0.0.1:9/maps/kalmar.png' }
  await page.goto(app)
  await send(page, 'Fetch the map.')

  const step = lastReply(page).locator('.wstep.download')
  await expect(step).toHaveClass(/is-err/)
  await expect(stepTitle(step)).toHaveText("Couldn't download kalmar.png from 127.0.0.1")
  await expect(step.locator('small')).toHaveText('not a public address: 127.0.0.1')
  await expect(lastReply(page)).toContainText('Hello there!')
  // and the model was told why
  const told = flm.requests.findLast((r) => r.messages.at(-1)?.role === 'tool')
  // refused before any request, it uses up neither a download nor a failure
  expect(told?.messages.at(-1)?.content).toBe(
    'Error: not a public address: 127.0.0.1\n\n10 of 10 downloads left in this answer; 10 more ' +
      'may fail.',
  )
})

test('a file downloaded shows where it came from, saves, and is listed as downloaded', async ({
  page,
  app,
}) => {
  const bytes = Buffer.from('name,people\nKalmar,41000\n')
  const stored = await fetch(app + '/store/files', {
    method: 'POST',
    headers: { 'X-Nektar-UI': '1', 'Content-Type': 'text/csv' },
    body: bytes,
  })
  const { hash } = (await stored.json()) as { hash: string }
  const asked = 'https://example.com/data/towns'
  const from = 'https://cdn.example.com/towns.csv'
  await seedConversations(app, [
    {
      id: 'towns',
      title: 'Towns',
      created: 1,
      messages: [
        { role: 'user', content: 'How many live in Kalmar?' },
        {
          role: 'assistant',
          content: 'About 41,000.',
          steps: [
            {
              kind: 'download',
              url: asked,
              finalUrl: from,
              name: 'towns.csv',
              mime: 'text/csv',
              size: bytes.length,
              hash,
              path: '/work/in/towns.csv',
              state: 'ok',
            },
          ],
          files: [{ name: 'towns.csv', hash, mime: 'text/csv', size: bytes.length, url: from }],
        },
      ],
    },
  ])
  await page.goto(app)
  await openConversation(page, 'Towns')

  // the step: the file, which saves, and the site it came from, past a redirect
  const step = lastReply(page).locator('.wstep.download')
  await expect(step).toHaveClass(/is-ok/)
  await expect(stepTitle(step)).toHaveText('Downloaded towns.csv from cdn.example.com')
  await expect(step.locator('small')).toHaveText('text/csv, 25 B')
  await openWork(lastReply(page))
  const site = step.getByRole('link', { name: 'cdn.example.com' })
  await expect(site).toHaveAttribute('href', from)
  await expect(site).toHaveAttribute('title', `${from}\n(asked for ${asked})`)
  const download = page.waitForEvent('download')
  await step.getByRole('button', { name: 'towns.csv' }).click()
  expect((await download).suggestedFilename()).toBe('towns.csv')
  expect(await readFile(await (await download).path())).toEqual(bytes)

  // the rail has it under its message, as downloaded
  await page.getByRole('button', { name: 'Files in this chat: 1' }).click()
  const rail = page.getByRole('complementary', { name: 'Files in this chat' })
  await expect(rail.locator('.chat-files__head')).toHaveText(/^Downloaded · /)
  await expect(rail.locator('.tile__open')).toHaveAttribute(
    'title',
    `Save towns.csv, downloaded from ${from}`,
  )

  // the Files page lists it as downloaded, with where it came from
  await page.getByRole('button', { name: 'Files', exact: true }).click()
  await expect(page.getByRole('group', { name: 'Show' })).toContainText('Downloaded1')
  await page.getByRole('button', { name: /^Generated/ }).click()
  await expect(page.getByRole('heading', { name: 'Nothing generated yet' })).toBeVisible()
  await page.getByRole('button', { name: /^Downloaded/ }).click()
  const row = page.locator('.file-row')
  await expect(row).toHaveCount(1)
  await expect(row.locator('.file-row__origin')).toHaveText('Downloaded')
  await expect(row.locator('.file-row__origin')).toHaveAttribute('title', `Downloaded from ${from}`)
  await expect(row.getByRole('link', { name: 'cdn.example.com' })).toHaveAttribute('href', from)

  // deleted there, the step still says what came from where, but has nothing to save
  await row.hover()
  await row.getByRole('button', { name: /^Delete / }).click()
  await page.locator('dialog.files-delete').getByRole('button', { name: 'Delete file' }).click()
  await expect(row).toHaveCount(0)
  await openConversation(page, 'Towns')
  await expect(stepTitle(step)).toHaveText('Downloaded towns.csv from cdn.example.com')
  await expect(step.getByRole('button', { name: 'towns.csv' })).toHaveCount(0)
  await expect(step.locator('b')).toHaveAttribute('title', 'Deleted since')
})
