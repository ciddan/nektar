// Nektar on a phone: the page installs as an app and takes the phone's whole width. The rail and
// the conversation list slide in over it as one drawer, the message box keeps its send button
// however narrow, a wide table scrolls in its own frame, and a touchscreen's Enter makes a new
// line, since its keyboard has no Shift+Enter.
import { expect, test } from './fixtures'
import { TEXT_MODEL, chooseModel, lastReply, seedConversations } from './helpers'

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

    // a tap on the page beside it closes it too
    await page.getByTitle('Conversations').click()
    await expect(list).toBeVisible()
    await page.mouse.click(PHONE.width - 10, PHONE.height / 2)
    await expect(list).toBeHidden()

    // and another view, from the rail
    await page.getByTitle('Conversations').click()
    await rail.getByRole('button', { name: 'Settings' }).click()
    await expect(page).toHaveURL(/#settings$/)
    await expect(list).toBeHidden()
    await expect(rail).toBeHidden()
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
    const send = (await page.getByRole('button', { name: 'Send' }).boundingBox())!
    expect(send.x + send.width).toBeLessThanOrEqual(composer.x + composer.width)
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
})
