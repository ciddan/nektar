// The desktop app in WebKitGTK: what the browser tests can't show, since they run in Chromium
// against nektar-server. Run with `pnpm e2e:app`.
import { spawn } from 'node:child_process'
import { existsSync, readFileSync, readdirSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:net'
import { join } from 'node:path'
import { REPO, freePort, startBackend } from '../backend'
import {
  TEXT_MODEL,
  VISION_MODEL,
  chooseModel,
  pdf,
  png,
  savedMessages,
  seedConversations,
  storeRequest,
} from '../helpers'
import { APP_BINARY, expect, test, type App } from './fixtures'
import { KEY } from './webdriver'

async function useModel(app: App, model: string) {
  await chooseModel(app.url, model)
  await app.session.reload()
}

async function send(app: App, text: string) {
  const box = await app.session.find('textarea[placeholder="Write a message..."]')
  await box.type(text + KEY.enter)
}

/** Opens a saved conversation from the sidebar. */
async function openConversation(app: App, title: string) {
  await app.session.click('[title="Conversations"]')
  await app.session.click('.navsession', title)
}

const lastReply = (app: App) => app.session.text('.msg-asst:last-of-type .md')

test('the window shows the page from its own server, the hummingbird drawn', async ({ app }) => {
  // a new chat, at its own address
  await expect.poll(() => app.session.url()).toBe(`${app.url}/#chat`)
  // some of the canvas's pixels are painted
  const painted = await app.session.run<number>(`
    const canvas = document.querySelector('.mascot canvas')
    const { data } = canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height)
    return data.filter((v, i) => i % 4 === 3 && v > 0).length`)
  expect(painted).toBeGreaterThan(0)
})

test('chats and settings outlast a restart on a new port', async ({ app, flm }) => {
  await useModel(app, TEXT_MODEL)
  await send(app, 'remember me')
  await expect.poll(() => lastReply(app)).toBe('Hello there!')
  expect(flm.last.model).toBe(TEXT_MODEL)

  await expect.poll(async () => (await savedMessages(app.url, 'remember me')).length).toBe(2)
  const oldUrl = app.url
  await app.restart()
  expect(app.url).not.toBe(oldUrl)
  await openConversation(app, 'remember me')
  await expect.poll(() => app.session.text('.msg-user')).toBe('remember me')
  const settings = await storeRequest(app.url, '/settings')
  expect(await settings.json()).toMatchObject({ model: TEXT_MODEL })
})

test('documents and pictures are read in the window', async ({ app, flm }, testInfo) => {
  await useModel(app, VISION_MODEL)
  const report = testInfo.outputPath('report.pdf')
  writeFileSync(report, pdf(['The NPU reads this page aloud.']))
  const dot = testInfo.outputPath('dot.png')
  writeFileSync(dot, png())

  await (await app.session.find("input[type=file][accept*='.pdf']")).type(report)
  await (await app.session.find("input[type=file][accept='image/*']")).type(dot)
  await expect.poll(() => app.session.text('.cchip')).toContain('1 page') // pdf.js read it
  await expect.poll(() => app.session.count('.cchip img.thumb')).toBe(1)
  await send(app, 'What is it?')

  await expect.poll(() => lastReply(app)).toBe('Hello there!')
  expect(flm.last.messages.at(-1)?.content).toEqual([
    {
      type: 'text',
      // the picture is named for the model, by a label made of its hash, and its size
      text: expect.stringMatching(
        /^Attached document "report\.pdf" \(1 page\):\n\n\[Page 1\]\nThe NPU reads this page aloud\.\n\n---\n\nWhat is it\?\n\n\(Attached: picture [0-9a-f]{6} \(4×4\)\.\)$/,
      ),
    },
    { type: 'image_url', image_url: { url: expect.stringMatching(/^data:image\/jpeg;base64,/) } },
  ])
})

test("a reply's web page runs sandboxed in the side panel", async ({ app }) => {
  const page =
    '<!doctype html><button onclick="this.textContent = 1">0</button><script>' +
    'try { parent.document.title; document.title = "reached the app" } catch { document.title = "sandboxed" }' +
    '</script>'
  await seedConversations(app.url, [
    {
      id: 'c1',
      title: 'A page',
      created: 0,
      messages: [
        { role: 'user', content: 'make a page' },
        { role: 'assistant', content: '```html\n' + page + '\n```', finish: 'stop' },
      ],
    },
  ])
  await app.session.reload()
  await openConversation(app, 'A page')
  await app.session.click('.artifact-card button', 'Open')

  const frame = await app.session.find('.artifact-content iframe')
  await app.session.still(frame) // the panel slides in
  expect(await frame.attribute('sandbox')).toBe('allow-scripts')
  await app.session.enterFrame(frame)
  await app.session.click('button')
  await expect.poll(() => app.session.text('button')).toBe('1')
  expect(await app.session.run('return document.title')).toBe('sandboxed')
  await app.session.enterFrame(null)
})

test("a message's picture opens large in the window", async ({ app }) => {
  const uploaded = await fetch(app.url + '/store/attachments', {
    method: 'POST',
    headers: { 'X-Nektar-UI': '1', 'Content-Type': 'image/png' },
    body: new Uint8Array(png(64, 48)),
  })
  expect(uploaded.ok).toBe(true)
  const { hash: picture } = await uploaded.json()
  await seedConversations(app.url, [
    {
      id: 'c1',
      title: 'A picture',
      created: 0,
      messages: [{ role: 'user', content: 'look', images: [picture] }],
    },
  ])
  await app.session.reload()
  await openConversation(app, 'A picture')
  await app.session.click('.msgimg')
  const open = () =>
    app.session.run<boolean>('return !!document.querySelector("dialog.lightbox")?.open')
  await expect.poll(open).toBe(true)
  await app.session.click('dialog.lightbox [title="Close"]')
  await expect.poll(open).toBe(false)
})

test('the window stays on the page', async ({ app }) => {
  await app.session.run('location.href = "https://example.com/"')
  await new Promise((resolve) => setTimeout(resolve, 500))
  expect(await app.session.url()).toBe(`${app.url}/#chat`)
})

test('a link to a new tab is left to the window, which opens it in the browser', async ({
  app,
}) => {
  // Tauri's opener plugin has a script that takes such clicks for its IPC, which the page can't
  // use. It handles tel: links too, which the window's own handler ignores, so the test opens
  // nothing.
  await app.session.run(`
    const link = Object.assign(document.createElement('a'), { href: 'tel:123', target: '_blank' })
    link.textContent = 'call'
    link.id = 'call'
    document.body.append(link)
    addEventListener('click', (e) => (window.cancelled = e.defaultPrevented))`)
  await app.session.click('#call')
  expect(await app.session.run('return window.cancelled')).toBe(false)
})

/** Calls one of the app's commands from the page (or the frame the session is in), and says
 * how it went. */
const invoke = (app: App, command: string, args: object = {}) =>
  app.session.run<string>(
    `const ipc = window.__TAURI_INTERNALS__
     if (!ipc) return 'no IPC'
     return ipc.invoke(arguments[0], arguments[1]).then(() => 'done', (why) => 'refused: ' + why)`,
    command,
    args,
  )

test("the page may take the files it's offered, and do nothing else in the app", async ({
  app,
}) => {
  // allowed, but nothing has been offered
  expect(await invoke(app, 'take_file', { id: 1 })).toBe('refused: no such file')
  expect(await invoke(app, 'plugin:app|version')).toMatch(/^refused: .*not allowed/)
  expect(await invoke(app, 'plugin:opener|open_url', { url: 'tel:1' })).toMatch(
    /^refused: .*not allowed/,
  )
})

test("a reply's web page can't reach the app", async ({ app }) => {
  await seedConversations(app.url, [
    {
      id: 'c1',
      title: 'A page',
      created: 0,
      messages: [
        { role: 'user', content: 'make a page' },
        { role: 'assistant', content: '```html\n<p>hi</p>\n```', finish: 'stop' },
      ],
    },
  ])
  await app.session.reload()
  await openConversation(app, 'A page')
  await app.session.click('.artifact-card button', 'Open')
  await app.session.enterFrame(await app.session.find('.artifact-content iframe'))
  expect(await invoke(app, 'take_file', { id: 1 })).toBe('no IPC') // Tauri leaves the frame out
  await app.session.enterFrame(null)
})

test('a triple-click selects one paragraph of a reply, not the ones after it', async ({ app }) => {
  const paragraphs = [
    'The first paragraph of the reply, long enough to reach past its middle.',
    'The second paragraph of the reply, the one clicked three times over.',
    'The third paragraph of the reply, which stays unselected.',
  ]
  await seedConversations(app.url, [
    {
      id: 'c1',
      title: 'Paragraphs',
      created: 0,
      messages: [
        { role: 'user', content: 'write some paragraphs' },
        {
          role: 'assistant',
          content: `${paragraphs.join('\n\n')}\n\n\`\`\`sh\nls\n\`\`\`\n\nAfter the code.`,
          finish: 'stop',
        },
      ],
    },
  ])
  await app.session.reload()
  await openConversation(app, 'Paragraphs')
  const second = await app.session.find('.msg-asst .md p', 'The second paragraph')
  await app.session.still(second)
  await app.session.clickTimes(second, 3)
  const selected = await app.session.run<string>('return getSelection().toString()')
  expect(selected.trim()).toBe(paragraphs[1])
})

test('misspelt words in the composer are underlined', async ({ app }) => {
  // The window's picture, read back in the page: how many reddish pixels (the underline's)
  // are over the composer.
  const redOverComposer = () =>
    app.session.screenshot().then((picture) =>
      app.session.run<number>(
        `const [png, box] = arguments
        const image = new Image()
        image.src = 'data:image/png;base64,' + png
        return image.decode().then(() => {
          const scale = image.width / innerWidth
          const area = box.getBoundingClientRect()
          const canvas = document.createElement('canvas')
          canvas.width = image.width
          canvas.height = image.height
          const context = canvas.getContext('2d')
          context.drawImage(image, 0, 0)
          const { data } = context.getImageData(area.x * scale, area.y * scale,
            area.width * scale, area.height * scale)
          let red = 0
          for (let i = 0; i < data.length; i += 4)
            if (data[i] > 150 && data[i + 1] < 100 && data[i + 2] < 100) red++
          return red
        })`,
        picture.toString('base64'),
        box.ref,
      ),
    )
  const box = await app.session.find('textarea[placeholder="Write a message..."]')
  await box.type('Thsi sentense has misspelt wrods in it ')
  await expect
    .poll(redOverComposer, {
      message: 'WebKitGTK needs hunspell and an English dictionary installed',
    })
    .toBeGreaterThan(10)
  // the same words, unchecked, have none
  await app.session.run('arguments[0].spellcheck = false', box.ref)
  await expect.poll(redOverComposer).toBe(0)
})

test('an export waits in the temporary folder for the save dialog', async ({ app }) => {
  await useModel(app, TEXT_MODEL)
  await send(app, 'export me')
  await expect.poll(() => lastReply(app)).toBe('Hello there!')
  await app.session.click('[title="Export the conversation"]')
  await app.session.click('.pop.open button', 'Markdown')

  // the save dialog is open now; it isn't the page's, so WebDriver can't answer it
  const waiting = () =>
    readdirSync(app.tmp)
      .filter((name) => name.startsWith('nektar-export-'))
      .flatMap((folder) => readdirSync(join(app.tmp, folder)).map((f) => join(app.tmp, folder, f)))
  await expect.poll(waiting).toHaveLength(1)
  const [file] = waiting()
  expect(file).toMatch(/export-me\.md$/)
  expect(readFileSync(file!, 'utf8')).toContain('**You**\n\nexport me')
})

test('a second launch forwards to the first even with a different port', async ({ app }) => {
  const port = await freePort()
  const second = spawn(APP_BINARY, [], {
    env: { ...app.env, NEKTAR_PORT: String(port) },
    stdio: 'ignore',
  })
  const code = await new Promise((exited) => second.once('exit', exited))
  expect(code).toBe(0)
  expect(await app.session.url()).toBe(`${app.url}/#chat`)
  expect(await answers(`http://127.0.0.1:${port}`)).toBe(false)
})

test('a port another program holds is refused with a reason', async ({ app }) => {
  await app.session.end()
  await expect.poll(() => answers(app.url)).toBe(false)
  const port = await freePort()
  const holder = createServer().listen(port, '127.0.0.1')
  const blocked = spawn(APP_BINARY, [], {
    env: { ...app.env, NEKTAR_PORT: String(port) },
    stdio: ['ignore', 'ignore', 'pipe'],
  })
  let said = ''
  blocked.stderr?.on('data', (piece) => (said += piece))
  try {
    await expect.poll(() => said).toContain(`Port ${port} is taken by another program`)
  } finally {
    blocked.kill() // it waits for its message to be read
    holder.close()
  }
})

test.describe('without flm serve running', () => {
  test.use({ appStartsFlm: true })

  test('the app starts flm serve, and stops it on quitting', async ({ app }) => {
    await app.session.goto(`${app.url}/#settings/flm-serve`)
    await expect
      .poll(() => app.session.text('#flm-serve .status'))
      .toBe('Running, started by Nektar')
    expect(await answers(app.flmUrl)).toBe(true)
    // as when the user logs out (ending the WebDriver session kills the app outright)
    process.kill(appProcess(app), 'SIGTERM')
    await expect.poll(() => answers(app.flmUrl)).toBe(false)
  })
})

test('the app starts llama-server, and stops it on quitting', async ({ app }) => {
  await app.session.goto(`${app.url}/#settings/llama-serve`)
  await expect
    .poll(() => app.session.text('#llama-serve .status'))
    .toBe('Running, started by Nektar')
  const status = await app.session.run<{ url: string }>(
    "return fetch('/llama/serve', { headers: { 'X-Nektar-UI': '1' } }).then((r) => r.json())",
  )
  expect(await answers(status.url)).toBe(true)
  process.kill(appProcess(app), 'SIGTERM')
  await expect.poll(() => answers(status.url)).toBe(false)
})

test.describe('on a server elsewhere', () => {
  test.use({ appElsewhere: true })

  test('the window opens on the server the setting names, and the app starts none of its own', async ({
    app,
    elsewhere,
  }) => {
    expect(app.url).toBe(elsewhere!.url)
    const painted = await app.session.run<number>(`
      const canvas = document.querySelector('.mascot canvas')
      const { data } = canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height)
      return data.filter((v, i) => i % 4 === 3 && v > 0).length`)
    expect(painted).toBeGreaterThan(0)
    // the app's own would start llama-server, as the test before this one shows
    await new Promise((done) => setTimeout(done, 1000))
    expect(processesOf(app, 'fake-llama-server')).toEqual([])
  })
})

test('Settings open the window on a server elsewhere, once it answers', async ({
  app,
  flm,
}, testInfo) => {
  const elsewhere = await startBackend(flm.url, testInfo.outputPath('elsewhere'))
  const settingsFile = join(app.env.XDG_CONFIG_HOME!, 'io.github.ciddan.nektar', 'app.json')
  const firstApp = appProcess(app)
  try {
    await app.session.goto(`${app.url}/#settings/general`)
    await expect
      .poll(() => app.session.text('#remote-server + .field .sub'))
      .toContain("This window shows this computer's Nektar")
    await app.session.click('#remote-server button', 'On')
    const address = await app.session.find('#remote-server-address')

    // nothing answers there: the app says so, and keeps what it had
    const silent = `http://127.0.0.1:${await freePort()}`
    await address.type(silent)
    await app.session.click('#remote-server + .field button', 'Connect')
    await expect
      .poll(() => app.session.text('.serve-problem'))
      .toContain(`${silent}/ doesn't answer`)
    expect(existsSync(settingsFile)).toBe(false)

    await address.clear()
    await address.type(elsewhere.url)
    await app.session.click('#remote-server + .field button', 'Connect')
    await expect
      .poll(() => existsSync(settingsFile) && JSON.parse(readFileSync(settingsFile, 'utf8')))
      .toEqual({ remote: true, server: elsewhere.url })
    // the app starts again, on that server: its own has stopped
    await expect
      .poll(() => processesOf(app, 'nektar').filter((pid) => pid !== firstApp))
      .toHaveLength(1)
    await expect.poll(() => answers(app.url)).toBe(false)
  } finally {
    for (const pid of processesOf(app, 'nektar')) {
      try {
        process.kill(pid)
      } catch {
        // gone already
      }
    }
    await elsewhere.stop()
  }
})

test('a server elsewhere that does not answer is named with a reason', async ({ app }) => {
  // a second launch would only bring the first forward
  await app.session.end()
  await expect.poll(() => answers(app.url)).toBe(false)
  const port = await freePort()
  const unanswered = spawn(APP_BINARY, [], {
    env: { ...app.env, NEKTAR_SERVER: `http://127.0.0.1:${port}` },
    stdio: ['ignore', 'ignore', 'pipe'],
  })
  let said = ''
  unanswered.stderr?.on('data', (piece) => (said += piece))
  try {
    await expect.poll(() => said).toContain(`http://127.0.0.1:${port}/ doesn't answer`)
  } finally {
    unanswered.kill() // it waits for its question to be answered
  }
})

/** The processes running `command` (in target/debug) with this test's temporary folder. */
function processesOf(app: App, command: string): number[] {
  const tmp = `TMPDIR=${app.tmp}`
  return readdirSync('/proc')
    .filter((name) => /^\d+$/.test(name))
    .filter((pid) => {
      try {
        const running = readFileSync(`/proc/${pid}/cmdline`, 'utf8').split('\0')[0]
        const env = readFileSync(`/proc/${pid}/environ`, 'utf8').split('\0')
        return running === join(REPO, 'target', 'debug', command) && env.includes(tmp)
      } catch {
        return false // gone, or not ours to read
      }
    })
    .map(Number)
}

/** The app’s process: the one running its binary with this test’s temporary folder. */
function appProcess(app: App): number {
  const [pid] = processesOf(app, 'nektar')
  if (pid === undefined) throw new Error(`no app on ${app.url}`)
  return pid
}

/** Something answers at the address. */
const answers = (url: string) =>
  fetch(url + '/v1/version').then(
    () => true,
    () => false,
  )
