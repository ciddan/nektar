// Nektar on a phone: the page installs as an app, the conversation list covers the page instead
// of squeezing it, and a touchscreen's Enter makes a new line, since its keyboard has no
// Shift+Enter.
import { expect, test } from './fixtures'
import { TEXT_MODEL, chooseModel, lastReply, seedConversations } from './helpers'

const PHONE = { width: 375, height: 812 }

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

  test('the conversation list covers the page, and closes on a choice', async ({ page, app }) => {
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
    const pageWidth = (await main.boundingBox())!.width

    await page.getByTitle('Conversations').click()
    const list = page.getByRole('complementary', { name: 'Conversations' })
    await expect(list).toBeVisible()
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
