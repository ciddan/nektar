// The page asks after a pod and its trainings every five seconds (src/lib/training-watch.svelte.ts).
// A test moves the page's clock on past each pause, in place of sitting through it: the page's own
// timer still has to be there, and to ask.
import type { Locator, Page } from '@playwright/test'
import { expect } from './fixtures'

/** the pause between two looks, in the page */
const BETWEEN_LOOKS_MS = 5000

/** Puts the page's clock in the test's hand; it runs on by itself all the same. Before `goto`. */
export const holdClock = (page: Page) => page.clock.install()

/** Stops the page's clock: what shows from here on is what the page asked for or was answered by
 * itself, and not one of its looks, until the test moves the clock on. After `holdClock`. */
export const stopClock = async (page: Page) =>
  page.clock.pauseAt((await page.evaluate(() => Date.now())) + 1000)

/** Waits for `shown` to contain `text`, which the page learns at one of its next looks. */
export const learns = (page: Page, shown: Locator, text: string | RegExp) =>
  expect(async () => {
    await page.clock.fastForward(BETWEEN_LOOKS_MS)
    await expect(shown).toContainText(text, { timeout: 400 })
  }).toPass({ intervals: [50] })
