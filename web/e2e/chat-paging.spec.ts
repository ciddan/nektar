// A long chat draws only the messages near what is on screen (thread-window.svelte.ts): it opens
// at its newest, draws older ones as the reader scrolls up without the view moving, follows a
// reply at the bottom, and draws an older message jumped to, then newer ones up to the newest.
import type { Page } from '@playwright/test'
import { seedChat } from '../scripts/seed-chat'
import { lastReply, questionTurns } from './chat'
import { expect, test } from './fixtures'
import { TEXT_MODEL, chooseModel, send } from './helpers'

test.describe.configure({ timeout: 90_000 })

/** questions in the seeded chat, each with its reply */
const QUESTIONS = 60
const NEWEST = `#msg-a${QUESTIONS - 1}`
/** the most messages drawn at once: thread-window.svelte.ts's MOST, and a batch over it */
const MOST_DRAWN = 60 + 12

const LINES = Array.from({ length: 160 }, (_, k) => `Line ${k} of a long reply.\n\n`)

async function openSeeded(page: Page, app: string) {
  await seedChat(app, { id: 'long', title: 'A long chat', questions: QUESTIONS, pictures: 5 })
  await page.goto(app + '/#chat/long')
  await expect(page.locator(NEWEST)).toBeVisible()
}

const drawnCount = (page: Page) => page.locator('.thread [id^="msg-"]').count()

function position(page: Page) {
  return page.locator('.stage').evaluate((stage) => ({
    top: stage.scrollTop,
    fromEnd: stage.scrollHeight - stage.scrollTop - stage.clientHeight,
  }))
}

/** Scrolls the thread a step at a time, up (-1) or down (1), until `done`'s message is drawn and
 * the thread is at that end. Answers how many steps it took, the steps on which what was on screen
 * moved by other than the step, and the most messages drawn on the way. */
function scrollThrough(page: Page, direction: 1 | -1, done: string) {
  return page.locator('.stage').evaluate(
    async (stage, { way, until }) => {
      const loading = () =>
        [...stage.querySelectorAll('img')].some(
          (img) => !img.complete || (img.dataset.attachment && !img.src),
        )
      // until what was drawn has settled: its pictures loaded, and the frames after, in which the
      // thread keeps the view in place, painted
      const settle = async () => {
        let quiet = 0
        for (let k = 0; k < 300 && quiet < 3; k++) {
          await new Promise((painted) => requestAnimationFrame(painted))
          quiet = k > 0 && !loading() ? quiet + 1 : 0
        }
      }
      const firstOnScreen = () => {
        const top = stage.getBoundingClientRect().top
        return [...stage.querySelector('.thread')!.children].find(
          (item) => item.getBoundingClientRect().bottom > top + 1,
        )!
      }
      const atThatEnd = () =>
        way < 0
          ? stage.scrollTop === 0
          : stage.scrollHeight - stage.scrollTop - stage.clientHeight < 2
      const moves: [number, number, number][] = []
      let most = 0
      let steps = 0
      while (!(document.querySelector(until) && atThatEnd()) && steps < 2000) {
        const anchor = firstOnScreen()
        const before = anchor.getBoundingClientRect().top
        const room =
          way < 0 ? stage.scrollTop : stage.scrollHeight - stage.scrollTop - stage.clientHeight
        const step = Math.min(stage.clientHeight * 0.8, room)
        // as the reader's wheel does: it lets go of the end, then scrolls
        stage.dispatchEvent(new WheelEvent('wheel', { deltaY: way * step }))
        stage.scrollBy(0, way * step)
        await settle()
        steps++
        const moved = (before - anchor.getBoundingClientRect().top) * way
        // by a pixel or more: the thread scrolls by whole pixels, the steps don't
        if (anchor.isConnected && Math.abs(moved - step) > 1) moves.push([steps, moved, step])
        most = Math.max(most, stage.querySelectorAll('.thread [id^="msg-"]').length)
      }
      return { steps, moves, most, reached: !!document.querySelector(until) }
    },
    { way: direction, until: done },
  )
}

for (const [device, viewport] of [
  ['a computer', { width: 1280, height: 900 }],
  ['a phone', { width: 375, height: 812 }],
] as const) {
  test(`on ${device}, a long chat opens at its newest, and scrolls up to its first without the view moving`, async ({
    page,
    app,
  }) => {
    await page.setViewportSize(viewport)
    await openSeeded(page, app)
    await expect.poll(async () => (await position(page)).fromEnd).toBeLessThan(4)
    // its newest few drawn, not all of its messages
    expect(await drawnCount(page)).toBeLessThan(2 * QUESTIONS)

    const up = await scrollThrough(page, -1, '#msg-q0')
    expect(up.reached).toBe(true)
    expect(up.moves).toEqual([])
    expect(up.most).toBeLessThanOrEqual(MOST_DRAWN)
    // the newest went on the way up: the button back to the end draws them again
    await expect(page.locator(NEWEST)).toHaveCount(0)
    await page.locator('.jumpdown').click()
    await expect(page.locator(NEWEST)).toBeVisible()
    await expect.poll(async () => (await position(page)).fromEnd).toBeLessThan(4)
  })
}

test('a question asked in a long chat goes to the top, and its reply is followed at the bottom', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await openSeeded(page, app)
  const drawnBefore = await drawnCount(page)

  flm.replyPieces = LINES
  // at a pace, as the thread follows it as it grows
  flm.delay = 5
  flm.hold(6)
  await send(page, 'A question with a long answer')
  const reply = lastReply(page)
  await expect(reply).toContainText('Line 5 of')
  const asked = questionTurns(page).last()
  await expect
    .poll(() =>
      asked.evaluate(
        (question) =>
          question.getBoundingClientRect().top -
          document.querySelector('.stage')!.getBoundingClientRect().top,
      ),
    )
    .toBeLessThan(30)
  // the newest two are drawn with the others, and none of the old ones came back
  expect(await drawnCount(page)).toBeLessThanOrEqual(drawnBefore + 2)

  // following the reply's end, until the reader scrolls up
  flm.more(30)
  await page.locator('.jumpdown').click()
  flm.more(25)
  await expect(reply).toContainText('Line 60 of')
  await expect.poll(async () => (await position(page)).fromEnd).toBeLessThan(4)
  await page.locator('.stage').hover()
  await page.mouse.wheel(0, -600)
  await expect.poll(async () => (await position(page)).fromEnd).toBeGreaterThan(300)
  const left = (await position(page)).top
  flm.release()
  await expect(reply).toContainText('Line 159 of')
  expect((await position(page)).top).toBe(left)
})

test("a picture's message far back is drawn and gone to, and newer ones are drawn below it up to the newest", async ({
  page,
  app,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await openSeeded(page, app)
  await page.getByRole('button', { name: /^Files in this chat/ }).click()
  const rail = page.getByRole('complementary', { name: 'Files in this chat' })
  await rail.getByRole('button', { name: 'Oldest first' }).click()

  // the first question's picture: its message wasn't drawn
  await expect(page.locator('#msg-q0')).toHaveCount(0)
  await rail.locator('.tile__go').first().click()
  await expect(page.locator('#msg-q0')).toBeInViewport()
  await expect(page.locator(NEWEST)).toHaveCount(0)
  await expect(page.locator('.jumpdown')).toBeVisible()

  // down from it: newer messages are drawn under it, the view still, up to the newest
  const down = await scrollThrough(page, 1, NEWEST)
  expect(down.reached).toBe(true)
  expect(down.moves).toEqual([])
  expect(down.most).toBeLessThanOrEqual(MOST_DRAWN)

  // asked while reading an old message: the newest are drawn, the question at the top
  await rail.locator('.tile__go').first().click()
  await expect(page.locator('#msg-q0')).toBeInViewport()
  await expect(page.locator(NEWEST)).toHaveCount(0)
  await send(page, 'One more question')
  await expect(lastReply(page)).toContainText('Hello there!')
  await expect(page.locator(NEWEST)).toHaveCount(1)
  await expect(questionTurns(page).last()).toBeInViewport()
})
