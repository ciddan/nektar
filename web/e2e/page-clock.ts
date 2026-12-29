// The page asks after a pod and its trainings every five seconds (src/lib/training-watch.svelte.ts).
// A test moves the page's clock on past each pause, in place of sitting through it: the page's own
// timer still has to be there, and to ask.
import type { Locator, Page, Request } from '@playwright/test'
import { expect } from './fixtures'

/** the pause between two looks, in the page */
const BETWEEN_LOOKS_MS = 5000
/** The pauses that may go by before the page looks again: one, and one more for a look that ended
 * only as the clock was moved. */
const PAUSES_A_LOOK = 2
/** how long the page is given to show what a look told it, in real time */
const TO_SHOW_MS = 400

/** Puts the page's clock in the test's hand; it runs on by itself all the same. Before `goto`. */
export const holdClock = (page: Page) => page.clock.install()

/** Stops the page's clock: what shows from here on is what the page asked for or was answered by
 * itself, and not one of its looks, until the test moves the clock on. After `holdClock`. */
export const stopClock = async (page: Page) =>
  page.clock.pauseAt((await page.evaluate(() => Date.now())) + 1000)

/** a look: each asks for the notes that came, and nothing else does */
const isLook = (request: Request) => new URL(request.url()).pathname === '/trainings/notes'

/**
 * Waits for `shown` to contain `text`, which the page learns at one of its next looks. The server
 * may take a few looks to know it; that the page looks no more, or clearly less often than every
 * `BETWEEN_LOOKS_MS`, is an error.
 */
export async function learns(page: Page, shown: Locator, text: string | RegExp) {
  let pauses = 0
  let looking: Promise<unknown> | undefined
  const looks = (request: Request) => {
    if (!isLook(request)) return
    pauses = 0
    looking = request.response().catch(() => null)
  }
  const says = () =>
    expect(shown)
      .toContainText(text, { timeout: TO_SHOW_MS })
      .then(
        () => true,
        () => false,
      )
  page.on('request', looks)
  try {
    while (!(await says())) {
      if (pauses === PAUSES_A_LOOK) {
        const waited = (pauses * BETWEEN_LOOKS_MS) / 1000
        const what = `${shown} to say ${text instanceof RegExp ? text : JSON.stringify(text)}`
        throw new Error(`The page didn't look again within ${waited} s, waiting for ${what}`)
      }
      // the next pause begins once a look is answered
      await looking
      pauses++
      await page.clock.fastForward(BETWEEN_LOOKS_MS)
    }
  } finally {
    page.off('request', looks)
  }
}
