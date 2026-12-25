// Nektar on a phone: the page installs as an app and takes the phone's whole width. The rail and
// the conversation list slide in over it as one drawer, the message box keeps its send button
// however narrow, a wide table scrolls in its own frame, and a touchscreen's Enter makes a new
// line, since its keyboard has no Shift+Enter. The top bar keeps the title and one button, which
// opens the chat's settings in a sheet from the bottom.
import { readFile } from 'node:fs/promises'
import type { Page } from '@playwright/test'
import { expect, test } from './fixtures'
import {
  TEXT_MODEL,
  VISION_MODEL,
  chooseModel,
  lastReply,
  seedConversations,
  send,
  storeRequest,
} from './helpers'

const PHONE = { width: 375, height: 812 }
/** a folding phone's cover screen, about what a phone leaves with its text made bigger */
const SMALL_PHONE = { width: 280, height: 650 }

test('the page can be installed as an app, with its icons', async ({ page, app }) => {
  await page.goto(app)
  const href = await page.locator('link[rel=manifest]').getAttribute('href')
  const manifest = await page.request.get(new URL(href!, app).href)
  expect(manifest.headers()['content-type']).toBe('application/manifest+json')
  const { display, start_url, icons } = (await manifest.json()) as {
    display: string
    start_url: string
    icons: { src: string; sizes: string; purpose: string }[]
  }
  expect(display).toBe('standalone')
  expect(start_url).toBe('/')
  expect(icons.map((i) => `${i.sizes} ${i.purpose}`)).toEqual([
    '192x192 any',
    '512x512 any',
    '192x192 maskable',
    '512x512 maskable',
  ])
  for (const icon of icons) {
    const reply = await page.request.get(new URL(icon.src, app).href)
    expect(reply.headers()['content-type'], icon.src).toBe('image/png')
  }
})

test.describe('at a phone width', () => {
  test.use({ viewport: PHONE })

  test('the rail and the conversation list cover the page, and close on a choice', async ({
    page,
    app,
  }) => {
    await seedConversations(app, [
      {
        id: 'older',
        title: 'An older chat',
        created: 1,
        messages: [
          { role: 'user', content: 'Earlier message' },
          { role: 'assistant', content: 'Earlier reply' },
        ],
      },
    ])
    await page.goto(app)
    const main = page.locator('main.main')
    const rail = page.getByRole('navigation', { name: 'Sections' })
    // the page has all of the width: the rail waits in the drawer
    await expect(rail).toBeHidden()
    const pageWidth = (await main.boundingBox())!.width
    expect(pageWidth).toBe(PHONE.width)

    await page.getByTitle('Conversations').click()
    const list = page.getByRole('complementary', { name: 'Conversations' })
    await expect(list).toBeVisible()
    await expect(rail).toBeVisible()
    // over the page, which keeps its width
    expect((await main.boundingBox())!.width).toBe(pageWidth)

    await page.locator('.navsession', { hasText: 'An older chat' }).click()
    await expect(list).toBeHidden()
    await expect(page.getByText('Earlier reply')).toBeVisible()
    expect((await main.boundingBox())!.width).toBe(pageWidth)

    // it takes the page's whole width beside the rail, and closes with its own button
    await page.getByTitle('Conversations').click()
    await expect(list).toBeVisible()
    const drawer = (await list.boundingBox())!
    expect(drawer.x + drawer.width).toBe(PHONE.width)
    const close = list.getByTitle('Close')
    expect((await close.boundingBox())!.height).toBeGreaterThanOrEqual(40)
    await close.click()
    await expect(list).toBeHidden()

    // or Escape
    await page.getByTitle('Conversations').click()
    await expect(list).toBeVisible()
    await page.keyboard.press('Escape')
    await expect(list).toBeHidden()

    // and another view, from the rail
    await page.getByTitle('Conversations').click()
    await rail.getByRole('button', { name: 'Settings' }).click()
    await expect(page).toHaveURL(/#settings$/)
    await expect(list).toBeHidden()
    await expect(rail).toBeHidden()
  })

  test('the libraries fit the page, and their long descriptions wrap', async ({ page, app }) => {
    const long =
      'Upscales a picture from the chat and restores its detail, for a print or a wallpaper. '
    await storeRequest(app, '/skills/upscale', 'PUT', {
      name: 'Image upscale with a longer name than most',
      description: long.repeat(3),
      text: 'Ask for the size first.',
      updated: 1,
    })
    await storeRequest(app, '/prompts/upscale', 'PUT', {
      name: 'Image upscale with a longer name than most',
      text: long.repeat(3),
      updated: 1,
    })
    for (const [view, name] of [
      ['skills', 'Skills'],
      ['prompts', 'System prompts'],
    ]) {
      await page.goto(app + '#' + view)
      const list = page.getByRole('region', { name, exact: true })
      const row = list.locator('.library-row', { hasText: 'Image upscale' })
      await expect(row).toBeVisible()
      const body = page.locator('.page__body')
      const [shown, content] = await body.evaluate((b) => [b.clientWidth, b.scrollWidth])
      expect(content, view).toBe(shown)
      // more than one line of the description, and the row's buttons within reach
      const description = (await row.locator('small').boundingBox())!
      expect(description.height, view).toBeGreaterThan(24)
      const remove = (await row.getByTitle('Delete').boundingBox())!
      expect(remove.x + remove.width, view).toBeLessThanOrEqual(PHONE.width)
    }
  })

  test('a wide table scrolls in its frame, not the page', async ({ page, app }) => {
    const row =
      '| Ottawa Senators | 33 | 21 | 9 | 3 | 45 | Thu Dec 10 vs Vegas, 7:00 PM | Tim Stützle |'
    const table = [
      '| Team | GP | W | L | OTL | PTS | Next game | Top scorer |',
      '|---|---|---|---|---|---|---|---|',
      row,
    ].join('\n')
    await seedConversations(app, [
      {
        id: 'table',
        title: 'A table',
        created: 1,
        messages: [
          { role: 'user', content: 'The standings?' },
          { role: 'assistant', content: 'Here:\n\n' + table },
        ],
      },
    ])
    await page.goto(app)
    await page.getByTitle('Conversations').click()
    await page.locator('.navsession', { hasText: 'A table' }).click()
    const frame = page.locator('.md .tablewrap')
    await expect(frame).toBeVisible()
    const sizes = await frame.evaluate((wrap) => {
      const headers = [...wrap.querySelectorAll('th')].map(
        (th) => th.getBoundingClientRect().height,
      )
      return {
        frame: wrap.clientWidth,
        table: wrap.scrollWidth,
        tallestHeader: Math.max(...headers),
        lowestHeader: Math.min(...headers),
        page: document.documentElement.scrollWidth,
      }
    })
    expect(sizes.table).toBeGreaterThan(sizes.frame)
    expect(sizes.page).toBe(PHONE.width)
    // every header on one line, none broken letter by letter
    expect(sizes.tallestHeader).toBe(sizes.lowestHeader)
  })
})

test.describe('on a small phone', () => {
  test.use({ viewport: SMALL_PHONE })

  test('a long message wraps, and the send button stays in the box', async ({ page, app }) => {
    await chooseModel(app, TEXT_MODEL)
    await page.goto(app)
    const box = page.getByPlaceholder('Write a message...')
    await box.fill('A long message written on a phone, long enough to wrap over several lines.')
    const composer = (await page.locator('.composer').boundingBox())!
    const sendButton = (await page.getByRole('button', { name: 'Send' }).boundingBox())!
    expect(sendButton.x + sendButton.width).toBeLessThanOrEqual(composer.x + composer.width)
    expect(composer.x + composer.width).toBeLessThanOrEqual(SMALL_PHONE.width)
    expect(await box.evaluate((t) => t.scrollWidth <= t.clientWidth)).toBe(true)
    // A text field's own width, about 20 characters, is wider in Chrome on Android than here,
    // where it fits: there it pushed the send button out of the box. It has none.
    expect(await box.evaluate((t) => getComputedStyle(t).minWidth)).toBe('0px')
  })
})

test.describe('on a touchscreen', () => {
  test.use({ viewport: PHONE, hasTouch: true, isMobile: true })

  test('Enter makes a new line, and the send button sends', async ({ page, app }) => {
    await chooseModel(app, TEXT_MODEL)
    await page.goto(app)
    const box = page.getByPlaceholder('Write a message...')
    await box.fill('first line')
    await box.press('Enter')
    await box.pressSequentially('second line')
    await expect(box).toHaveValue('first line\nsecond line')
    await expect(page.getByText('Enter to send')).toHaveCount(0)

    await page.getByRole('button', { name: 'Send' }).click()
    await expect(lastReply(page).locator('.md')).not.toBeEmpty()
  })

  test('a chat tapped in the list takes its time away with the list', async ({ page, app }) => {
    await seedConversations(app, [
      {
        id: 'older',
        title: 'An older chat',
        created: 1,
        messages: [
          { role: 'user', content: 'Earlier message' },
          { role: 'assistant', content: 'Earlier reply' },
        ],
      },
    ])
    await page.goto(app)
    await page.getByTitle('Conversations').tap()
    const list = page.getByRole('complementary', { name: 'Conversations' })
    // not inside the list's role: a hidden list has none, and the row would be found nowhere
    const chosen = page.locator('.navsession', { hasText: 'An older chat' })
    await expect(chosen.locator('small')).toBeVisible()
    await chosen.tap()
    await expect(list).toBeHidden()
    await expect(page.getByText('Earlier reply')).toBeVisible()
    await expect(chosen.locator('small')).toHaveCSS('visibility', 'hidden')

    // A phone keeps :hover and focus on what was tapped, which Playwright's touch doesn't:
    // Chromium's DevTools hold them on the row instead. A hovered row shows its time on a
    // phone, but not once the list is closed.
    const devtools = await page.context().newCDPSession(page)
    const { root } = await devtools.send('DOM.getDocument')
    const { nodeId } = await devtools.send('DOM.querySelector', {
      nodeId: root.nodeId,
      selector: '.navsession',
    })
    await devtools.send('CSS.enable')
    await devtools.send('CSS.forcePseudoState', {
      nodeId,
      forcedPseudoClasses: ['hover', 'focus-within'],
    })
    await expect(chosen.locator('small')).toHaveCSS('visibility', 'hidden')
  })
})

const LONG_TITLE = 'Planning the spring trip to Lofoten, and the ferry times from Bodø in April'

/** A conversation with a long title, filling about 80% of the fake model's context, with a
 * system prompt to pick; opened at the page's width. */
async function openLongChat(page: Page, app: string) {
  await chooseModel(app, TEXT_MODEL)
  await storeRequest(app, '/prompts/planner', 'PUT', {
    name: 'Careful travel planner',
    text: 'You plan trips with care.',
    updated: 1,
  })
  await seedConversations(app, [
    {
      id: 'trip',
      title: LONG_TITLE,
      created: 1,
      // about 6,700 tokens each, by the page's guess
      messages: [1, 2, 3, 4].flatMap((n) => [
        { role: 'user', content: `Question ${n}: ` + 'grow '.repeat(4000) },
        { role: 'assistant', content: `Answer ${n}`, finish: 'stop' },
      ]),
    },
  ])
  await page.goto(app)
  await page.getByTitle('Conversations').click()
  await page.locator('.navsession', { hasText: LONG_TITLE }).click()
}

type Box = { x: number; y: number; width: number; height: number } | null

/** Something that must be on screen, whole, and big enough for a thumb. */
function onScreen(page: Page, name: string, box: Box) {
  expect(box, name).not.toBeNull()
  expect(box!.x, name).toBeGreaterThanOrEqual(0)
  expect(box!.x + box!.width, name).toBeLessThanOrEqual(page.viewportSize()!.width)
  expect(box!.height, name).toBeGreaterThanOrEqual(40)
}

for (const viewport of [PHONE, SMALL_PHONE]) {
  test.describe(`the top bar at ${viewport.width} px`, () => {
    test.use({ viewport })

    test('keeps every control on screen and cuts the title', async ({ page, app, flm }) => {
      flm.delay = 100
      await openLongChat(page, app)
      const top = page.locator('header.top')
      const title = top.getByTitle('Rename the conversation')
      const settings = top.getByRole('button', { name: 'Chat settings' })
      await expect(settings).toBeVisible()
      onScreen(page, 'Conversations', await top.getByTitle('Conversations').boundingBox())
      onScreen(page, 'the title', await title.boundingBox())
      onScreen(page, 'Chat settings', await settings.boundingBox())
      // the title gives way, with "…", rather than push the button out
      expect(await title.evaluate((t) => t.scrollWidth > t.clientWidth)).toBe(true)
      expect(await title.evaluate((t) => getComputedStyle(t).textOverflow)).toBe('ellipsis')
      // the context is nearly full: the button shows it in the warning colour
      await expect(settings).toHaveClass(/full/)
      // the wider bar's chips and export stay away
      await expect(top.getByRole('button', { name: /^Model:/ })).toHaveCount(0)
      await expect(top.getByTitle('Export the conversation')).toHaveCount(0)

      // while Nektar answers, a dot by the title, with everything still on screen
      await send(page, 'slow and short')
      const dot = top.getByRole('img', { name: /Thinking|Writing|Reading the prompt|Summarizing/ })
      await expect(dot).toBeVisible()
      expect((await dot.boundingBox())!.x).toBeGreaterThanOrEqual(0)
      onScreen(page, 'Chat settings', await settings.boundingBox())
      expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(viewport.width)
    })

    test('the sheet picks a model, a prompt and how the work shows, and exports', async ({
      page,
      app,
    }) => {
      await openLongChat(page, app)
      const settings = page.getByRole('button', { name: 'Chat settings' })
      const sheet = page.getByRole('dialog', { name: 'Chat settings' })

      // the model, from its list in the sheet
      await settings.click()
      await expect(sheet).toBeVisible()
      onScreen(page, 'the sheet', await sheet.boundingBox())
      await sheet.getByRole('button', { name: /Qwen3:0.6b/i }).click()
      const models = page.getByRole('dialog', { name: 'Model' })
      await models.getByRole('button', { name: /Hauhau/i }).click()
      await expect(models).toBeHidden()
      await expect
        .poll(async () => (await (await storeRequest(app, '/settings')).json()).model)
        .toBe(VISION_MODEL)

      // the system prompt, after going back from its list once
      await settings.click()
      await sheet.getByRole('button', { name: /^None/ }).click()
      const prompts = page.getByRole('dialog', { name: 'System prompt' })
      await prompts.getByRole('button', { name: 'Back' }).click()
      await expect(sheet).toBeVisible()
      await sheet.getByRole('button', { name: /^None/ }).click()
      await prompts.getByRole('button', { name: /Careful travel planner/ }).click()
      await expect(prompts).toBeHidden()
      await expect
        .poll(async () => (await (await storeRequest(app, '/conversations/trip')).json()).promptId)
        .toBe('planner')
      await settings.click()
      await expect(sheet.getByRole('button', { name: /Careful travel planner/ })).toBeVisible()

      // how replies show their work, in every chat
      const between = sheet.getByRole('button', { name: 'Between the text' })
      await between.click()
      await expect(between).toHaveAttribute('aria-pressed', 'true')
      await expect
        .poll(async () => (await (await storeRequest(app, '/settings')).json()).workView)
        .toBe('between')

      // and export, as Markdown
      const download = page.waitForEvent('download')
      await sheet.getByRole('button', { name: /Markdown/ }).click()
      expect(await readFile(await (await download).path(), 'utf8')).toContain('Answer 4')
      await expect(sheet).toBeHidden()
    })

    test('the sheet closes with a tap beside it, a swipe down or Escape', async ({ page, app }) => {
      await openLongChat(page, app)
      const settings = page.getByRole('button', { name: 'Chat settings' })
      const sheet = page.getByRole('dialog', { name: 'Chat settings' })

      await settings.click()
      await expect(sheet).toBeVisible()
      await page.mouse.click(viewport.width / 2, 20)
      await expect(sheet).toBeHidden()
      await expect(settings).toBeFocused()

      // a short pull on the handle: it goes back up; a long one closes it
      await settings.click()
      // once it has risen, or gone back up
      const settled = () =>
        sheet.evaluate((s) => Promise.all(s.getAnimations().map((a) => a.finished)))
      await settled()
      const handle = (await sheet.locator('.sheet__handle').boundingBox())!
      const x = handle.x + handle.width / 2
      const y = handle.y + handle.height / 2
      await page.mouse.move(x, y)
      await page.mouse.down()
      await page.mouse.move(x, y + 30, { steps: 4 })
      await page.mouse.up()
      await expect(sheet).toBeVisible()
      await settled()
      await page.mouse.move(x, y)
      await page.mouse.down()
      await page.mouse.move(x, y + 200, { steps: 6 })
      await page.mouse.up()
      await expect(sheet).toBeHidden()

      await settings.click()
      await page.keyboard.press('Escape')
      await expect(sheet).toBeHidden()
    })

    test('the title renames on a tap, in the whole bar', async ({ page, app }) => {
      await openLongChat(page, app)
      await page.getByTitle('Rename the conversation').click()
      const field = page.getByRole('textbox', { name: 'Conversation title' })
      await expect(field).toBeFocused()
      await expect(page.getByRole('button', { name: 'Chat settings' })).toBeHidden()
      expect((await field.boundingBox())!.width).toBeGreaterThan(viewport.width - 40)
      await field.fill('Lofoten')
      await field.press('Enter')
      await expect(page.getByTitle('Rename the conversation')).toHaveText('Lofoten')
      await expect(page.getByRole('button', { name: 'Chat settings' })).toBeVisible()
    })
  })
}

test('a window narrowed to a phone with the list open gives the page all of it at once', async ({
  page,
  app,
}) => {
  await page.setViewportSize({ width: 1200, height: 800 })
  await page.goto(app)
  await page.getByTitle('Conversations').click()
  await expect(page.getByRole('complementary', { name: 'Conversations' })).toBeVisible()
  await page.setViewportSize(PHONE)
  // not squeezed while the list's column slides away
  expect((await page.locator('main.main').boundingBox())!.width).toBe(PHONE.width)
})

for (const viewport of [PHONE, SMALL_PHONE]) {
  test(`the conversation list fits its drawer at ${viewport.width} px`, async ({ page, app }) => {
    await page.setViewportSize(viewport)
    await seedConversations(app, [
      { id: 'long', title: LONG_TITLE, created: 1, messages: [{ role: 'user', content: 'Hi' }] },
    ])
    await page.goto(app)
    await page.getByTitle('Conversations').click()
    const list = page.getByRole('complementary', { name: 'Conversations' })
    await expect(list).toBeVisible()
    const edge = await list.evaluate((nav) => nav.getBoundingClientRect().right)
    const parts = {
      'New chat': list.getByRole('button', { name: 'New chat', exact: true }),
      'the search': list.getByPlaceholder('Search conversations'),
      'the title': list.locator('.navsession', { hasText: 'Planning' }),
      'its time': list.locator('.navsession', { hasText: 'Planning' }).locator('small'),
      'Import a chat': list.getByRole('button', { name: 'Import a chat' }),
    }
    for (const [name, part] of Object.entries(parts)) {
      const box = (await part.boundingBox())!
      expect(box.x + box.width, name).toBeLessThanOrEqual(edge)
    }
    // the title gives way to its time
    const title = list.locator('.navsession', { hasText: 'Planning' }).locator('span').first()
    expect(await title.evaluate((t) => t.scrollWidth > t.clientWidth)).toBe(true)
  })
}
