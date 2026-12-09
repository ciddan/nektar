// Web search in the chat: the model searches, and the reply lists each search it made. A search
// that fails keeps its query, with the reason on the line below.
import { expect, test } from './fixtures'
import { TEXT_MODEL, chooseModel, lastReply, send } from './helpers'

const QUERY = 'Ottawa Senators schedule December 2026 and the top scorer this season'
const REFUSED =
  'DuckDuckGo answered with its bot check, so web search is off for 5 minutes. For search ' +
  'that keeps working, give the chat a SearXNG instance (NEKTAR_SEARX=URL, or --searx URL)'

test('a failed search shows its query and why, and the model is told', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  // DuckDuckGo's bot check, as the server reports it
  await page.route('**/web/search?**', (route) =>
    route.fulfill({ status: 502, json: { error: REFUSED } }),
  )
  flm.searchCall = QUERY
  await page.goto(app)
  await page.getByTitle('Options').click()
  await page.getByRole('button', { name: /Web search/ }).click()
  await send(page, 'When do the Senators play next?')

  const step = lastReply(page).locator('.wstep')
  await expect(step).toHaveClass(/is-err/)
  const query = step.locator('b')
  await expect(query).toHaveText(QUERY)
  // all of it: its line isn't cut off by the reason beside it
  const line = query.locator('..')
  expect(await line.evaluate((span) => span.scrollWidth <= span.clientWidth)).toBe(true)
  await expect(step.locator('small')).toHaveText(REFUSED)

  // the model reads why, and answers without it
  await expect(lastReply(page).locator('.md')).toContainText('Hello there!')
  const result = flm.last.messages.find((m) => m.role === 'tool')
  expect(result?.content).toBe('Error: ' + REFUSED)
})
