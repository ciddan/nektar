// How the thread moves while a reply is written: a question asked goes to the top, and the reply
// is written under it while the thread stays still. Following the reply's end is the reader's
// choice, and any scroll of theirs lets go of it at once, however fast the reply comes.
//
// These tests are about the growing itself, so their replies are written at a pace (`flm.delay`).
// They are held as well, wherever a test needs the reply no further than a line, or still going.
import type { Locator, Page } from '@playwright/test'
import { expect, test } from './fixtures'
import { TEXT_MODEL, chooseModel, send } from './helpers'

const LINES = Array.from({ length: 160 }, (_, k) => `Line ${k} of a long reply.\n\n`)

/** where the thread is scrolled to, and how far from its end */
function position(page: Page) {
  return page.locator('.stage').evaluate((stage) => ({
    top: stage.scrollTop,
    fromEnd: stage.scrollHeight - stage.scrollTop - stage.clientHeight,
  }))
}

/** how far the newest question is below the top of the thread's box */
function questionFromTop(page: Page) {
  return page.locator('.stage').evaluate((stage) => {
    const asked = [...stage.querySelectorAll('.turn-user')].at(-1)!
    return asked.getBoundingClientRect().top - stage.getBoundingClientRect().top
  })
}

test('a question goes to the top, and its reply is written under it with the thread still', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  await send(page, 'First question')
  await expect(page.locator('.msg-asst')).toContainText('Hello there!')

  flm.replyPieces = LINES
  flm.delay = 5
  flm.hold(6)
  await send(page, 'A question with a long answer')
  const reply = page.locator('.msg-asst').last()
  await expect(reply).toContainText('Line 5 of')
  await expect.poll(() => questionFromTop(page)).toBeLessThan(30)
  const pinned = (await position(page)).top

  // the reply grows past the page, and the thread doesn't move
  flm.more(75)
  await expect(reply).toContainText('Line 80 of')
  expect((await position(page)).top).toBe(pinned)
  expect(await questionFromTop(page)).toBeLessThan(30)

  // the button to the end says the reply is still being written, and follows it
  const jump = page.locator('.jumpdown')
  await expect(jump).toHaveClass(/writing/)
  await jump.click()
  await expect.poll(async () => (await position(page)).fromEnd).toBeLessThan(4)
  flm.release()
  await expect(reply).toContainText('Line 159 of')
  await expect.poll(async () => (await position(page)).fromEnd).toBeLessThan(4)
})

test('a wheel turned up lets go of a fast reply at once, and the reply no longer pulls', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  flm.replyPieces = LINES
  flm.hold(41)
  await send(page, 'A question with a long answer')
  const reply = page.locator('.msg-asst').last()
  await expect(reply).toContainText('Line 40 of')
  await page.locator('.jumpdown').click()
  await expect.poll(async () => (await position(page)).fromEnd).toBeLessThan(4)

  // a token or more comes every frame: the wheel wins all the same
  await page.locator('.stage').hover()
  flm.delay = 8
  flm.more(100)
  await expect(reply).toContainText('Line 45 of')
  await page.mouse.wheel(0, -400)
  await expect.poll(async () => (await position(page)).fromEnd).toBeGreaterThan(300)
  const left = (await position(page)).top
  flm.release()
  await expect(reply).toContainText('Line 159 of')
  expect((await position(page)).top).toBe(left)
  await expect(page.locator('.jumpdown')).toBeVisible()

  // back at the end by the reader's own scroll, the thread follows again
  await page.mouse.wheel(0, 100_000)
  await expect.poll(async () => (await position(page)).fromEnd).toBeLessThan(4)
})

test.describe('on a phone', () => {
  test.use({ viewport: { width: 375, height: 812 }, hasTouch: true, isMobile: true })

  /** written a word at a time, so that the end moves a line now and then, not every frame */
  const WORDS = Array.from({ length: 2400 }, (_, k) => `word${k} `)

  /** Enter makes a new line on a touchscreen: the button sends. */
  async function ask(page: Page, text: string) {
    await page.getByPlaceholder('Write a message...').fill(text)
    await page.getByRole('button', { name: /^Send/ }).tap()
  }

  /** Moves a finger over the box, `step` pixels a frame: down by `dy`, or up if negative. */
  async function drag(page: Page, box: Locator, dy: number, step = 2) {
    const at = (await box.boundingBox())!
    const x = at.x + at.width / 2
    let y = at.y + at.height / 2 - dy / 2
    const touch = await page.context().newCDPSession(page)
    await touch.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y }] })
    for (let moved = 0; moved < Math.abs(dy); moved += step) {
      y += step * Math.sign(dy)
      await touch.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [{ x, y }] })
      await page.evaluate(() => new Promise(requestAnimationFrame))
    }
    await touch.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] })
    await touch.detach()
  }

  const place = (box: Locator) =>
    box.evaluate((el) => ({
      top: el.scrollTop,
      fromEnd: el.scrollHeight - el.scrollTop - el.clientHeight,
    }))

  test('a slow drag lets go of the reply, and one back down to its end follows it again', async ({
    page,
    app,
    flm,
  }) => {
    await chooseModel(app, TEXT_MODEL)
    await page.goto(app)
    flm.replyPieces = WORDS
    flm.hold(251)
    await ask(page, 'A question with a long answer')
    const stage = page.locator('.stage')
    const reply = page.locator('.msg-asst').last()
    await expect(reply).toContainText('word250 ')
    await page.locator('.jumpdown').tap()
    await expect.poll(async () => (await place(stage)).fromEnd).toBeLessThan(4)

    const followed = (await place(stage)).top
    flm.delay = 25
    flm.more(250)
    await drag(page, stage, 100)
    // the finger's last step may still be on its way to the page
    const left = await place(stage)
    // no further than the text that came before the finger scrolled
    expect(left.top).toBeLessThan(followed + 40)
    flm.delay = 0
    flm.more(100)
    await expect(reply).toContainText('word600 ')
    expect(Math.abs((await place(stage)).top - left.top)).toBeLessThan(4)

    // the button, then a drag up and swipes down, until they reach the end of the growing reply
    flm.delay = 12
    flm.release()
    await page.locator('.jumpdown').tap()
    await drag(page, stage, 40)
    await expect(async () => {
      // one right after the other: the reply grows about as far in the time between two
      for (let swipe = 0; swipe < 3; swipe++) await drag(page, stage, -500, 100)
      // it follows again a moment after the finger is let up
      await expect
        .poll(async () => (await place(stage)).fromEnd, { timeout: 400, intervals: [50] })
        .toBeLessThan(4)
    }).toPass()
    const back = (await place(stage)).top
    await expect.poll(async () => (await place(stage)).top).toBeGreaterThan(back + 100)
    await expect.poll(async () => (await place(stage)).fromEnd).toBeLessThan(4)
  })

  test('a slow drag lets go of the thinking being written', async ({ page, app, flm }) => {
    await chooseModel(app, TEXT_MODEL)
    await page.goto(app)
    flm.thinkPieces = WORDS
    flm.replyPieces = ['Done.']
    flm.hold(301)
    await ask(page, 'A question to think about')
    const thinking = page.locator('.thinking__body')
    await expect(thinking).toContainText('word300 ')
    await expect.poll(async () => (await place(thinking)).fromEnd).toBeLessThan(4)
    const followed = await place(thinking)
    flm.delay = 25
    flm.more(200)
    await drag(page, thinking, 100)
    const left = await place(thinking)
    expect(left.top).toBeLessThan(followed.top + 40)
    flm.delay = 0
    flm.more(100)
    await expect(thinking).toContainText('word600 ')
    expect(Math.abs((await place(thinking)).top - left.top)).toBeLessThan(4)
  })

  test('the keyboard closing after a question doesn’t make the thread follow', async ({
    page,
    app,
    flm,
  }) => {
    await chooseModel(app, TEXT_MODEL)
    await page.goto(app)
    await ask(page, 'First question')
    await expect(page.locator('.msg-asst')).toContainText('Hello there!')
    flm.replyPieces = WORDS
    flm.delay = 4
    flm.hold(6)
    await page.setViewportSize({ width: 375, height: 512 })
    await ask(page, 'A question with a long answer')
    const reply = page.locator('.msg-asst').last()
    await expect(reply).toContainText('word5 ')
    await page.setViewportSize({ width: 375, height: 812 })
    flm.release()
    await expect(reply).toContainText('word400 ')
    expect((await place(page.locator('.stage'))).fromEnd).toBeGreaterThan(300)
    await expect(page.locator('.turn-user').last()).toBeInViewport()
  })
})

test.describe('a box opened while the reply is written', () => {
  const WORDS = Array.from({ length: 1000 }, (_, k) => `word${k} `)

  const isOpen = (box: Locator) => box.evaluate((el) => (el as HTMLDetailsElement).open)
  /** how many characters `box` holds, those in what is closed too */
  const textLength = (box: Locator) => box.evaluate((el) => el.textContent.length)
  const topOf = (box: Locator) => box.evaluate((el) => el.getBoundingClientRect().top)

  test('the thinking opens and closes at each click, however fast it is written', async ({
    page,
    app,
    flm,
  }) => {
    await chooseModel(app, TEXT_MODEL)
    await page.goto(app)
    // for longer than the clicks take, on a slow machine too
    flm.thinkPieces = [...WORDS, ...WORDS, ...WORDS]
    flm.replyPieces = ['Done.']
    flm.delay = 8
    await send(page, 'A question to think about')
    const thinking = page.locator('details.thinking')
    await expect(thinking).toContainText('word20 ')
    // as slow as a phone: words come in between a click and the page hearing of it
    const cdp = await page.context().newCDPSession(page)
    await cdp.send('Emulation.setCPUThrottlingRate', { rate: 4 })
    for (let k = 0; k < 16; k++) {
      const was = await isOpen(thinking)
      await thinking.locator('summary').click()
      // the next dozen words don't change it back
      const length = await textLength(thinking)
      await expect.poll(() => textLength(thinking)).toBeGreaterThan(length + 100)
      expect(await isOpen(thinking), `click ${k + 1}`).toBe(!was)
    }
    await expect(thinking.locator('.tlabel')).toHaveText('Thinking')
  })

  test('its head stays under the mouse pressed on it, and what it opens stays in sight', async ({
    page,
    app,
    flm,
  }) => {
    await chooseModel(app, TEXT_MODEL)
    await page.goto(app)
    flm.replyPieces = WORDS
    let words = 50
    flm.hold(words)
    await page.setViewportSize({ width: 700, height: 600 })
    await send(page, 'A question with a long answer')
    const thinking = page.locator('details.thinking')
    const head = thinking.locator('summary')
    await head.click()
    await expect.poll(() => isOpen(thinking)).toBe(false)

    // the thread follows the reply from the moment it is longer than the page
    const stage = page.locator('.stage')
    const reply = page.locator('.msg-asst').last()
    while ((await stage.evaluate((el) => el.scrollHeight - el.clientHeight)) <= 10) {
      flm.more(10)
      words += 10
      await expect(reply).toContainText(`word${words - 1} `)
    }
    await stage.evaluate((el) => (el.scrollTop = el.scrollHeight))
    await head.hover()
    await page.mouse.down()
    const pressed = await topOf(head)
    // written on from here, for longer than the test takes: a line before the press would have
    // moved the head from under the mouse
    flm.delay = 25
    flm.release()
    const written = await stage.evaluate((el) => el.scrollHeight)
    await expect.poll(() => stage.evaluate((el) => el.scrollHeight)).toBeGreaterThan(written + 50)
    expect(await topOf(head)).toBe(pressed)
    await page.mouse.up()
    await expect.poll(() => isOpen(thinking)).toBe(true)
    // nor does it move with the next few lines of the reply
    const length = await textLength(reply)
    await expect.poll(() => textLength(reply)).toBeGreaterThan(length + 200)
    expect(await topOf(head)).toBe(pressed)
  })
})
