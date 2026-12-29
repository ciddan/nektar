// Pictures the model makes with a ComfyUI workflow a skill carries (generate_image): the step in
// the reply, the pictures with it, and Stop taking the job off ComfyUI's queue. And pictures made
// in the background, ComfyUI sharing the GPU side by side: the chat goes on, and a note says when
// they are done, with Nektar's look at them.
import { createHash } from 'node:crypto'
import { createServer } from 'node:http'
import type { Duplex } from 'node:stream'
import {
  answerOf,
  expectOnlyAnswer,
  chatNamed,
  chatRowsIn,
  lastReply,
  questionsIn,
  repliesIn,
  statsOf,
  stepResults,
} from './chat'
import { expect, test } from './fixtures'
import {
  TEXT_MODEL,
  VISION_MODEL,
  chooseModel,
  openWork,
  openConversation,
  seedConversations,
  png,
  send,
  storeRequest,
} from './helpers'
import { repliesSaved } from './saved'

const WORKFLOW = {
  // a LoraManager stacker with the LoRAs the model may switch on, as its editor exports it
  '64': {
    class_type: 'Lora Stacker (LoraManager)',
    _meta: { title: '@loras' },
    inputs: {
      text: '',
      loras: {
        __value__: [
          { name: 'film_grain_v2', strength: 1, clipStrength: 1, active: false },
          { name: 'detail_slider', strength: 1, clipStrength: 1, active: false },
        ],
      },
    },
  },
  '6': {
    class_type: 'CLIPTextEncode',
    _meta: { title: 'Positive @prompt' },
    inputs: { text: 'a cat', clip: ['4', 1] },
  },
  '9': {
    class_type: 'SaveImage',
    _meta: { title: 'Save' },
    inputs: { filename_prefix: 'nektar', images: ['8', 0] },
  },
}

/** A websocket frame, as a server sends it: text, or with `binary`, bytes. */
function frame(payload: Buffer, binary = false): Buffer {
  const kind = binary ? 0x82 : 0x81
  const head =
    payload.length < 126
      ? Buffer.from([kind, payload.length])
      : Buffer.from([kind, 126, payload.length >> 8, payload.length & 0xff])
  return Buffer.concat([head, payload])
}

const textFrame = (text: string) => frame(Buffer.from(text))

/** A stand-in ComfyUI that runs jobs: each is done at once, unless `hold` keeps it queued; with
 * `progress`, its websocket tells that the last job is on node 6, 3 of its 20 steps done, with a
 * preview of the picture from KJNodes' node and one from ComfyUI, a PNG. */
async function fakeComfy() {
  const comfy = {
    hold: false,
    progress: false,
    prompts: [] as { prompt: unknown; client_id: string }[],
    deleted: [] as unknown[],
    url: '',
    close: () => {},
  }
  const picture = png(8, 6)
  const server = createServer((req, res) => {
    let body = ''
    req.on('data', (chunk: Buffer) => (body += chunk.toString()))
    req.on('end', () => {
      const url = req.url ?? ''
      res.setHeader('content-type', 'application/json')
      if (url === '/object_info') {
        res.end(
          JSON.stringify({
            CLIPTextEncode: {
              input: { required: { text: ['STRING', { multiline: true }], clip: ['CLIP'] } },
            },
            SaveImage: { input: { required: { images: ['IMAGE'] } } },
            'Lora Stacker (LoraManager)': {
              input: { required: { text: ['AUTOCOMPLETE_TEXT_LORAS', {}] } },
            },
            LoraLoader: {
              input: {
                required: {
                  lora_name: [['film_grain_v2.safetensors', 'detail_slider.safetensors']],
                },
              },
            },
          }),
        )
      } else if (url === '/prompt') {
        comfy.prompts.push(JSON.parse(body))
        res.end(JSON.stringify({ prompt_id: `job-${comfy.prompts.length}` }))
      } else if (url === '/queue' && req.method === 'POST') {
        comfy.deleted.push(JSON.parse(body))
        res.end('{}')
      } else if (url === '/queue') {
        // a job deleted leaves the queue, as in ComfyUI
        const deleted = new Set(
          comfy.deleted.flatMap((d) => (d as { delete?: string[] }).delete ?? []),
        )
        const pending = comfy.hold
          ? comfy.prompts
              .map((_, k) => [k, `job-${k + 1}`, {}, {}, []])
              .filter(([, id]) => !deleted.has(id as string))
          : []
        res.end(JSON.stringify({ queue_running: [], queue_pending: pending }))
      } else if (url.startsWith('/history/')) {
        const id = url.slice('/history/'.length)
        const images = [{ filename: 'nektar_00001_.png', subfolder: '', type: 'output' }]
        const done = { status: { completed: true }, outputs: { '9': { images } } }
        res.end(JSON.stringify(comfy.hold ? {} : { [id]: done }))
      } else if (url.startsWith('/view')) {
        res.setHeader('content-type', 'image/png')
        res.end(picture)
      } else {
        res.statusCode = 404
        res.end('{}')
      }
    })
  })
  const sockets: Duplex[] = []
  server.on('upgrade', (req, socket: Duplex) => {
    sockets.push(socket)
    const key = req.headers['sec-websocket-key'] ?? ''
    const accept = createHash('sha1')
      .update(key + '258EAFA5-E914-47DA-95CA-C5AB0DC85B11')
      .digest('base64')
    socket.write(
      'HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n' +
        `Sec-WebSocket-Accept: ${accept}\r\n\r\n`,
    )
    const tell = setInterval(() => {
      if (!comfy.progress || !comfy.prompts.length) return
      clearInterval(tell)
      const job = `job-${comfy.prompts.length}`
      socket.write(
        textFrame(JSON.stringify({ type: 'executing', data: { node: '6', prompt_id: job } })),
      )
      const steps = { value: 3, max: 20, node: '6', prompt_id: job }
      socket.write(textFrame(JSON.stringify({ type: 'progress', data: steps })))
      const kj = { node_id: '12', step: 3, total: 20, mime: 'image/jpeg', image: '/9j/kj' }
      socket.write(textFrame(JSON.stringify({ type: 'kj_preview_override', data: kj })))
      // ComfyUI's own: kind 1, then the picture's type, 2 for a PNG
      socket.write(frame(Buffer.concat([Buffer.from([0, 0, 0, 1, 0, 0, 0, 2]), picture]), true))
    }, 20)
    socket.on('close', () => clearInterval(tell))
    socket.on('error', () => clearInterval(tell))
  })
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve))
  const address = server.address()
  if (!address || typeof address === 'string') throw new Error('no address')
  comfy.url = `http://127.0.0.1:${address.port}`
  comfy.close = () => {
    for (const socket of sockets) socket.destroy()
    server.close()
  }
  return comfy
}

/** Points the backend at ComfyUI, and gives it a skill that carries the workflow. */
async function withWorkflow(app: string, comfyUrl: string) {
  const settings = await fetch(app + '/llama/serve/settings', {
    method: 'POST',
    headers: { 'X-Nektar-UI': '1', 'Content-Type': 'application/json' },
    body: JSON.stringify({
      command: null,
      models_dir: null,
      idle_minutes: null,
      extra_args: '',
      url: null,
      comfyui: comfyUrl,
      hand_over: false,
    }),
  })
  expect(settings.ok).toBe(true)
  const upload = await fetch(app + '/store/files', {
    method: 'POST',
    headers: { 'X-Nektar-UI': '1', 'Content-Type': 'application/json' },
    body: JSON.stringify(WORKFLOW),
  })
  const { hash } = (await upload.json()) as { hash: string }
  await storeRequest(app, '/skills/portraits', 'PUT', {
    name: 'Portraits',
    description: 'when the user wants a picture of someone',
    text: 'Write the prompt as tags.',
    updated: 1,
    files: [
      {
        name: 'portrait.json',
        hash,
        mime: 'application/json',
        description: 'The portrait workflow.',
      },
    ],
  })
}

test('the model makes a picture with a skill’s workflow, and the reply shows it', async ({
  page,
  app,
  flm,
}) => {
  const comfy = await fakeComfy()
  await chooseModel(app, TEXT_MODEL)
  await withWorkflow(app, comfy.url)
  flm.skillCall = 'Portraits'
  flm.imageCall = {
    skill: 'Portraits',
    file: 'portrait.json',
    slots: { prompt: 'a red fox\nin snow', loras: { film_grain_v2: 0.6 } },
    // in the reply, not in the background
    wait: true,
  }
  await page.goto(app)
  await send(page, 'a fox, please')
  await expectOnlyAnswer(lastReply(page), 'Hello there!')

  const step = lastReply(page).locator('.img')
  await expect(step.locator('summary')).toContainText(
    'Made a picture with portrait.json from Portraits',
  )
  await expect(stepResults(step)).toHaveText(/^\d+(\.\d)? s$/)
  // ComfyUI shares the GPU side by side: the step says the model waited for it
  await expect(step.locator('.waited')).toHaveText('waited')
  await openWork(lastReply(page))
  // it opens to the slots as set, the prompt in full
  await step.locator('summary').click()
  await expect(step.locator('dt')).toHaveText(['prompt', 'loras'])
  await expect(step.locator('dd')).toHaveText(['a red fox\nin snow', 'film_grain_v2 0.6'])
  // the picture is with the reply, to see larger and to save
  await expect(lastReply(page).locator('.outpic img')).toHaveAttribute('alt', 'nektar_00001_.png')
  await expect(lastReply(page).locator('.outchip')).toContainText('nektar_00001_.png')

  // ComfyUI ran the workflow with the slot set; the model was told of the picture
  expect(comfy.prompts).toHaveLength(1)
  type Lora = { name: string; active: boolean; strength: number }
  // LoraManager's own key for the list
  type Loras = { inputs: { loras: { __value__: Lora[] } } }
  const sent = comfy.prompts[0]?.prompt as Record<string, Loras> | undefined
  const loras = sent?.['64']?.inputs.loras['__value__']
  expect(loras?.map((l) => [l.name, l.active, l.strength])).toEqual([
    ['film_grain_v2', true, 0.6],
    ['detail_slider', false, 1],
  ])
  const tools = flm.last.messages.filter((m) => m.role === 'tool')
  expect(JSON.stringify(tools.at(-1)?.content)).toContain('nektar_00001_.png (8×6)')

  // the reply shows the picture's preview; enlarged, it is the picture itself
  await repliesSaved(app, 'a fox, please')
  await page.reload()
  await openConversation(page, 'a fox, please')
  const shown = lastReply(page).locator('.outpic img')
  await expect(shown).toHaveAttribute('src', /^\/store\/attachments\/[0-9a-f]{64}\/preview$/)
  await expect(shown).toHaveJSProperty('naturalWidth', 8)
  await shown.click()
  const enlarged = page.locator('dialog.lightbox img')
  await expect(enlarged).toHaveAttribute('src', /^\/store\/attachments\/[0-9a-f]{64}$/)
  await expect(enlarged).toHaveJSProperty('naturalWidth', 8)
  comfy.close()
})

test('Escape that closes the reply’s picture leaves the reply going', async ({
  page,
  app,
  flm,
}) => {
  const comfy = await fakeComfy()
  await chooseModel(app, TEXT_MODEL)
  await withWorkflow(app, comfy.url)
  flm.skillCall = 'Portraits'
  flm.imageCall = { skill: 'Portraits', file: 'portrait.json', wait: true }
  await page.goto(app)
  // the reply after the picture is a slow one, still going while the picture is shown large
  flm.hold()
  await send(page, 'a slow fox, please')
  await expect(answerOf(lastReply(page))).toContainText('xxx')
  flm.trickle()

  const lightbox = page.locator('dialog.lightbox')
  await lastReply(page).locator('.outpic').click()
  await expect(lightbox).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(lightbox).toHaveCount(0)
  await expect(page.locator('.send')).toHaveAttribute('title', 'Stop')
  expect(flm.disconnects).toBe(0)

  // with nothing to close, it stops the reply
  await page.keyboard.press('Escape')
  await expect(lastReply(page)).toContainText('Stopped.')
  comfy.close()
})

test('Stop takes the picture being made off ComfyUI’s queue', async ({ page, app, flm }) => {
  const comfy = await fakeComfy()
  comfy.hold = true
  await chooseModel(app, TEXT_MODEL)
  await withWorkflow(app, comfy.url)
  flm.skillCall = 'Portraits'
  flm.imageCall = { skill: 'Portraits', file: 'portrait.json', wait: true }
  flm.thinkBeforeTools = 'A portrait, then: the workflow it needs.'
  await page.goto(app)
  await send(page, 'a fox, please')

  const step = lastReply(page).locator('.img')
  await expect(step.locator('summary')).toContainText('Makes a picture with portrait.json')
  await expect(stepResults(step)).toHaveText('queued')
  await expect(page.locator('header.top')).toContainText('Making a picture')
  // as ComfyUI's websocket tells: the node by its title, its steps, and a bar of them
  comfy.progress = true
  await expect(stepResults(step)).toHaveText(/^Positive · step 3 of 20 · \d+ s$/)
  await expect(step.getByRole('progressbar')).toHaveAttribute('aria-valuenow', '3')
  // and the newest preview of the picture, while the step is closed: ComfyUI's, as the workflow
  // has no KJNodes node to send its own
  const preview = step.getByRole('img', { name: 'Preview so far' })
  await expect(preview).toHaveAttribute('src', /^data:image\/png;base64,/)
  await expect(preview).toBeVisible()
  // the model isn't writing while ComfyUI works: its speed stays what it was, not falling
  const speed = page.locator('header.top').getByText('tok/s')
  const was = await speed.textContent()
  expect(was).toMatch(/^~[\d.,]+ tok\/s$/)
  // (over a second, as the step counts them)
  const seconds = async () =>
    Number(/(\d+) s$/.exec((await stepResults(step).textContent()) ?? '')?.[1])
  const since = await seconds()
  await expect.poll(seconds).toBeGreaterThanOrEqual(since + 2)
  await expect(speed).toHaveText(was ?? '')
  // on a narrow page the line wraps, but the busy dots stay in one row
  const wide = page.viewportSize()
  await page.setViewportSize({ width: 480, height: wide?.height ?? 800 })
  const dots = step.locator('summary .dots')
  const box = await dots.boundingBox()
  const dot = await dots.locator('i').first().boundingBox()
  expect(box?.height).toBeLessThanOrEqual((dot?.height ?? 0) + 1)
  if (wide) await page.setViewportSize(wide)
  // the time goes on while ComfyUI says nothing, as while it decodes and saves
  const before = await stepResults(step).textContent()
  await expect(stepResults(step)).not.toHaveText(before ?? '', { timeout: 3000 })
  await page.getByRole('button', { name: 'Stop' }).click()

  await expect(step.locator('summary')).toContainText('Stopped making a picture')
  await expect(step.getByRole('progressbar')).toHaveCount(0)
  await expect(preview).toHaveCount(0)
  await expect.poll(() => comfy.deleted).toEqual([{ delete: ['job-1'] }])
  await openWork(lastReply(page))
  await step.locator('summary').click()
  await expect(step).toContainText('No slots set')
  comfy.close()
})

test('a picture made in the background lets the chat go on, then lands with Nektar’s look', async ({
  page,
  app,
  flm,
}) => {
  const comfy = await fakeComfy()
  comfy.hold = true
  await chooseModel(app, VISION_MODEL)
  await withWorkflow(app, comfy.url)
  flm.skillCall = 'Portraits'
  flm.imageCall = { skill: 'Portraits', file: 'portrait.json' }
  await page.goto(app)
  await send(page, 'a fox, please')
  // the reply is written, the picture still being made
  await expectOnlyAnswer(lastReply(page), 'Hello there!')
  const step = page.locator('.img').first()
  await expect(step.locator('summary')).toContainText('Makes a picture with portrait.json')
  await expect(step.locator('summary')).toContainText('in the background')
  const making = page.locator('.jobs')
  await expect(making).toContainText(/1 picture in the making · \d+ s/)
  const sidebar = page.getByTitle('Conversations')
  const row = chatNamed(page, 'a fox, please')
  await sidebar.click()
  await expect(row.locator('.nav-making')).toBeVisible()
  await sidebar.click()
  // its job keeps the step up to date: the node, its steps, and the newest preview
  comfy.progress = true
  await expect(stepResults(step)).toHaveText(/^Positive · step 3 of 20 · \d+ s$/)
  await expect(step.getByRole('img', { name: 'Preview so far' })).toBeVisible()

  // meanwhile the chat goes on, and then the user goes to a new chat
  flm.skillCall = null
  flm.imageCall = null
  await send(page, 'a name for it?')
  await expect(repliesIn(page)).toHaveCount(2)
  await expectOnlyAnswer(lastReply(page), 'Hello there!')
  await sidebar.click()
  await page.getByRole('button', { name: 'New chat' }).click()
  if (!(await row.isVisible())) await sidebar.click()

  // done: the chat is marked for something new, and opened, it shows the note and the look
  comfy.hold = false
  await expect(row.locator('.nav-unread')).toBeVisible()
  await expect(row.locator('.nav-making')).toHaveCount(0)
  await row.click()
  await expect(row.locator('.nav-unread')).toHaveCount(0)
  if (await row.isVisible()) await sidebar.click()
  const note = page.getByRole('note')
  await expect(note).toContainText(/The picture is done · asked for at \d/)
  await expect(note.locator('img')).toHaveCount(1)
  await expect(repliesIn(page)).toHaveCount(3)
  await expectOnlyAnswer(lastReply(page), 'Hello there!')
  await expect(step.locator('summary')).toContainText('Made a picture with portrait.json')
  await expect(step.locator('summary')).not.toContainText('in the background')
  await expect(step.locator('.waited')).toHaveCount(0)
  await expect(making).toHaveCount(0)
  // the look was sent the picture with the note
  const said = flm.requests.at(-1)?.messages.at(-1)?.content
  expect(Array.isArray(said) && said.some((part) => part.type === 'image_url')).toBe(true)
  // the note leads up to the picture's step
  await note.getByRole('button', { name: 'Go to it' }).click()
  await expect(step).toBeInViewport()
  comfy.close()
})

test('a picture made in the background has its own Stop', async ({ page, app, flm }) => {
  const comfy = await fakeComfy()
  comfy.hold = true
  await chooseModel(app, TEXT_MODEL)
  await withWorkflow(app, comfy.url)
  flm.skillCall = 'Portraits'
  flm.imageCall = { skill: 'Portraits', file: 'portrait.json' }
  await page.goto(app)
  await send(page, 'a fox, please')
  await expectOnlyAnswer(lastReply(page), 'Hello there!')
  const step = lastReply(page).locator('.img')
  await expect(stepResults(step)).toHaveText('queued')
  // the reply is written: the composer's Stop is gone, the step has its own
  await step.getByRole('button', { name: 'Stop this picture' }).click()
  await expect(step.locator('summary')).toContainText('Stopped making a picture')
  await expect.poll(() => comfy.deleted).toEqual([{ delete: ['job-1'] }])
  // with a note that says so, and no look
  await expect(page.getByRole('note')).toContainText('You stopped the picture')
  await expect(repliesIn(page)).toHaveCount(1)
  comfy.close()
})

test('a page opened while a picture is made in the background follows it to its end', async ({
  page,
  app,
  flm,
}) => {
  const comfy = await fakeComfy()
  comfy.hold = true
  await chooseModel(app, TEXT_MODEL)
  await withWorkflow(app, comfy.url)
  flm.skillCall = 'Portraits'
  flm.imageCall = { skill: 'Portraits', file: 'portrait.json' }
  await page.goto(app)
  await send(page, 'a fox, please')
  await expectOnlyAnswer(lastReply(page), 'Hello there!')
  await repliesSaved(app, 'a fox, please')
  await page.reload()
  const step = lastReply(page).locator('.img')
  await expect(step.getByRole('button', { name: 'Stop this picture' })).toBeVisible()
  await expect(page.locator('.jobs')).toContainText('1 picture in the making')
  comfy.hold = false
  await expect(step.locator('summary')).toContainText('Made a picture with portrait.json')
  await expect(page.getByRole('note')).toContainText('The picture is done')
  await expect(page.locator('.jobs')).toHaveCount(0)
  comfy.close()
})

test('a message queued in another chat makes its picture there, and the page shows it all', async ({
  page,
  app,
  flm,
}) => {
  const comfy = await fakeComfy()
  await chooseModel(app, TEXT_MODEL)
  await withWorkflow(app, comfy.url)
  await seedConversations(app, [
    {
      id: 'older',
      title: 'An older chat',
      created: 1,
      messages: [
        { role: 'user', content: 'Earlier message' },
        { role: 'assistant', content: 'Earlier answer', finish: 'stop' },
      ],
    },
  ])
  await page.goto(app)
  flm.hold()
  await send(page, 'a slow one')
  await expect(answerOf(lastReply(page))).toContainText('xxx')
  await page.getByTitle('Conversations').click()
  await chatNamed(page, 'An older chat').click()
  await page.getByTitle('Conversations').click()
  await send(page, 'a fox, please')
  await expect(page.locator('.queued__turn')).toHaveCount(1)
  flm.skillCall = 'Portraits'
  flm.imageCall = { skill: 'Portraits', file: 'portrait.json', wait: true }
  flm.thinkBeforeTools = 'A portrait then.'
  flm.release()

  await expect(questionsIn(page)).toHaveCount(2)
  const step = lastReply(page).locator('.img')
  await expect(step.locator('summary')).toContainText('Made a picture with portrait.json')
  await expectOnlyAnswer(lastReply(page), 'Hello there!')
  await expect(statsOf(lastReply(page))).toBeVisible()
  comfy.close()
})

test('a picture queued in a new chat, sent while another is shown, is all there when opened', async ({
  page,
  app,
  flm,
}) => {
  const comfy = await fakeComfy()
  comfy.hold = true
  await chooseModel(app, TEXT_MODEL)
  await withWorkflow(app, comfy.url)
  await page.goto(app)
  flm.hold()
  await send(page, 'a slow one')
  await expect(answerOf(lastReply(page))).toContainText('xxx')
  // a new chat, where the picture waits its turn
  await page.keyboard.press('Control+Shift+O')
  await send(page, 'a fox, please')
  await expect(page.locator('.queued__turn')).toHaveCount(1)
  flm.skillCall = 'Portraits'
  flm.imageCall = { skill: 'Portraits', file: 'portrait.json', wait: true }
  // back to the chat being answered, which ends there; the picture's turn begins meanwhile
  const sidebar = page.getByTitle('Conversations')
  await sidebar.click()
  await chatNamed(page, 'a slow one').click()
  if (await chatRowsIn(page).first().isVisible()) await sidebar.click()
  flm.release()
  await expect(statsOf(lastReply(page))).toBeVisible()
  await expect.poll(() => comfy.prompts.length).toBe(1)

  await sidebar.click()
  await chatNamed(page, 'a fox, please').click()
  if (await chatRowsIn(page).first().isVisible()) await sidebar.click()
  const step = lastReply(page).locator('.img')
  await expect(step.locator('summary')).toContainText('Makes a picture with portrait.json')
  comfy.hold = false
  await expect(step.locator('summary')).toContainText('Made a picture with portrait.json')
  await expectOnlyAnswer(lastReply(page), 'Hello there!')
  await expect(statsOf(lastReply(page))).toBeVisible()
  comfy.close()
})
