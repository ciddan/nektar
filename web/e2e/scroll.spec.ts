// How the thread moves while a reply is written: a question asked goes to the top, and the reply
// is written under it while the thread stays still. Following the reply's end is the reader's
// choice, and any scroll of theirs lets go of it at once, however fast the reply comes.
import type { Page } from '@playwright/test'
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
  flm.delay = 25
  await send(page, 'A question with a long answer')
  const reply = page.locator('.msg-asst').last()
  await expect(reply).toContainText('Line 5 of')
  await expect.poll(() => questionFromTop(page)).toBeLessThan(30)
  const pinned = (await position(page)).top

  // the reply grows past the page, and the thread doesn't move
  await expect(reply).toContainText('Line 80 of')
  expect((await position(page)).top).toBe(pinned)
  expect(await questionFromTop(page)).toBeLessThan(30)

  // the button to the end says the reply is still being written, and follows it
  const jump = page.locator('.jumpdown')
  await expect(jump).toHaveClass(/writing/)
  await jump.click()
  await expect.poll(async () => (await position(page)).fromEnd).toBeLessThan(4)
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
  flm.delay = 4
  await send(page, 'A question with a long answer')
  const reply = page.locator('.msg-asst').last()
  await expect(reply).toContainText('Line 40 of')
  await page.locator('.jumpdown').click()
  await expect.poll(async () => (await position(page)).fromEnd).toBeLessThan(4)

  // a token or more comes every frame: the wheel wins all the same
  await page.locator('.stage').hover()
  await page.mouse.wheel(0, -400)
  await expect.poll(async () => (await position(page)).fromEnd).toBeGreaterThan(300)
  const left = (await position(page)).top
  await expect(reply).toContainText('Line 159 of')
  expect((await position(page)).top).toBe(left)
  await expect(page.locator('.jumpdown')).toBeVisible()

  // back at the end by the reader's own scroll, the thread follows again
  await page.mouse.wheel(0, 100_000)
  await expect.poll(async () => (await position(page)).fromEnd).toBeLessThan(4)
})
