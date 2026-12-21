// Finding text in the open chat (FindBar.svelte): Ctrl+F, or the phone's button, opens a bar
// that finds what the messages show, those not drawn yet included, goes to each match, and
// highlights them.
import type { Page } from '@playwright/test'
import { seedChat } from '../scripts/seed-chat'
import { expect, test } from './fixtures'
import { seedConversations } from './helpers'

test.describe.configure({ timeout: 90_000 })

/** questions in the seeded chat, each with its reply */
const QUESTIONS = 40

async function openSeeded(page: Page, app: string) {
  await seedChat(app, { id: 'long', title: 'A long chat', questions: QUESTIONS, pictures: 0 })
  await page.goto(app + '/#chat/long')
  await expect(page.locator(`#msg-a${QUESTIONS - 1}`)).toBeVisible()
}

/** The text of each range of a highlight: the matches the bar highlights. */
const highlighted = (page: Page, name: 'find' | 'find-current') =>
  page.evaluate(
    (name) => [...(CSS.highlights.get(name)?.values() ?? [])].map((r) => String(r)),
    name,
  )

const bar = (page: Page) => page.getByRole('search')
const box = (page: Page) => page.getByRole('textbox', { name: 'Find in this chat' })
const count = (page: Page) => bar(page).locator('.find__count')

test('Ctrl+F finds a message not drawn yet, goes to it, and Escape closes the bar', async ({
  page,
  app,
}) => {
  await openSeeded(page, app)
  const composer = page.locator('.composer textarea')
  await composer.focus()

  // WebKitGTK repaints a highlight's ranges as they are added to it or taken from it, not a
  // highlight replaced in the registry: the bar keeps the ones it registered
  const registered = () =>
    page.evaluate(() => {
      const kept = window as unknown as { found?: unknown; current?: unknown }
      kept.found ??= CSS.highlights.get('find')
      kept.current ??= CSS.highlights.get('find-current')
      return (
        !!kept.found &&
        kept.found === CSS.highlights.get('find') &&
        kept.current === CSS.highlights.get('find-current')
      )
    })
  expect(await registered()).toBe(true)

  await page.keyboard.press('ControlOrMeta+f')
  await expect(box(page)).toBeFocused()
  // an early reply: far from the newest, so not drawn when the chat opens
  await expect(page.locator('#msg-a3')).toHaveCount(0)
  await box(page).fill('answer 3: WHAT')
  await expect(count(page)).toHaveText('1 of 1')
  await expect(
    page.locator('#msg-a3').getByRole('heading', { name: 'Answer 3: what' }),
  ).toBeInViewport()
  await expect.poll(() => highlighted(page, 'find-current')).toEqual(['Answer 3: what'])

  // nothing found
  await box(page).fill('no such words')
  await expect(count(page)).toHaveText('No matches')
  await expect(bar(page).getByRole('button', { name: 'Next match' })).toBeDisabled()

  await box(page).press('Escape')
  await expect(bar(page)).toHaveCount(0)
  await expect(composer).toBeFocused()
  expect(await highlighted(page, 'find')).toEqual([])
  expect(await highlighted(page, 'find-current')).toEqual([])
  expect(await registered()).toBe(true)
})

test('Enter and Shift+Enter go from match to match, from where the reader is', async ({
  page,
  app,
}) => {
  await openSeeded(page, app)
  await page.keyboard.press('ControlOrMeta+f')
  // twice in each reply: in its table and in the line under it
  await box(page).fill('epsilon')
  const total = QUESTIONS * 2
  await expect(count(page)).toHaveText(new RegExp(`^\\d+ of ${total}$`))
  // from the messages on screen, at the chat's end: not its first match
  const first = Number((await count(page).textContent())!.split(' ')[0])
  expect(first).toBeGreaterThan(total - 6)

  // the matches drawn are highlighted, the one gone to apart
  await expect.poll(async () => (await highlighted(page, 'find')).length).toBeGreaterThan(4)
  expect(await highlighted(page, 'find-current')).toEqual(['epsilon'])

  await box(page).press('Shift+Enter')
  await expect(count(page)).toHaveText(`${first - 1} of ${total}`)
  await box(page).press('Enter')
  await box(page).press('Enter')
  await expect(count(page)).toHaveText(`${first + 1} of ${total}`)
  // after the last, the first, far back in the chat
  for (let k = first + 1; k < total; k++) await box(page).press('Enter')
  await expect(count(page)).toHaveText(`${total} of ${total}`)
  await box(page).press('Enter')
  await expect(count(page)).toHaveText(`1 of ${total}`)
  await expect(page.locator('#msg-a0 .mdtable')).toBeInViewport()

  // Ctrl+F again selects what was typed, to type over
  await page.locator('#msg-a0').click()
  await page.keyboard.press('ControlOrMeta+f')
  await expect(box(page)).toBeFocused()
  await page.keyboard.type('delta')
  await expect(box(page)).toHaveValue('delta')
})

test("a match in a reply's closed work panel opens it", async ({ page, app }) => {
  const said = 'Let me look in the cupboard first.'
  await seedConversations(app, [
    {
      id: 'work',
      title: 'Some work',
      created: Date.now(),
      messages: [
        { role: 'user', content: 'Where are the cups?' },
        {
          role: 'assistant',
          content: `${said} They are on the top shelf.`,
          steps: [{ kind: 'run', language: 'python', code: 'print("shelf")', state: 'ok' }],
          rounds: [{ reasoning: 0, content: said.length, steps: 1 }],
          finish: 'stop',
        },
      ],
    },
  ])
  await page.goto(app + '/#chat/work')
  const panel = page.locator('details.work')
  await expect(panel).not.toHaveAttribute('open')

  await page.keyboard.press('ControlOrMeta+f')
  await box(page).fill('cupboard')
  await expect(count(page)).toHaveText('1 of 1')
  await expect(panel).toHaveAttribute('open')
  await expect.poll(() => highlighted(page, 'find-current')).toEqual(['cupboard'])
})

test.describe('at a phone width', () => {
  test.use({ viewport: { width: 375, height: 812 } })

  test("the top bar's button opens the bar", async ({ page, app }) => {
    await openSeeded(page, app)
    await page.getByRole('button', { name: 'Find in this chat' }).click()
    await expect(box(page)).toBeFocused()
    await box(page).fill('Question 5:')
    await expect(count(page)).toHaveText('1 of 1')
    await expect(page.locator('#msg-q5')).toBeInViewport()
    await bar(page).getByRole('button', { name: 'Close' }).click()
    await expect(bar(page)).toHaveCount(0)
  })
})
