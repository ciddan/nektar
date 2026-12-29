// Web search in the chat: the model searches, and the reply lists each search it made. A search
// that fails keeps its query, with the reason on the line below.
import { answerOf, lastReply, statsOf } from './chat'
import { expect, test } from './fixtures'
import { TEXT_MODEL, chooseModel, openConversation, seedConversations, send } from './helpers'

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
  // the stand-in DuckDuckGo answers with its bot check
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
  await expect(answerOf(lastReply(page))).toContainText('Hello there!')
  const result = flm.last.messages.find((m) => m.role === 'tool')
  expect(result?.content).toBe(
    'Error: ' + REFUSED + '\n\n9 of 10 rounds of searches and pages left in this answer.',
  )
  expect(flm.searches).toEqual([QUERY])
  // the top bar counts the last round's prompt and answer (42 and 3), not the first round's words
  // again, which that prompt holds
  await expect(page.locator('.top')).toContainText('45 tokens')
  await expect(statsOf(lastReply(page))).toContainText('6 tokens written')
})

test('a search of one engine names it, and asks it alone', async ({
  page,
  appWithSearx: app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  flm.searchCall = 'hummingbirds'
  flm.searchEngine = 'brave'
  await page.goto(app)
  await page.getByTitle('Options').click()
  await page.getByRole('button', { name: /Web search/ }).click()
  await send(page, 'Look for hummingbirds on Brave')

  const step = lastReply(page).locator('.wstep')
  await expect(step).toContainText('Searches hummingbirds with brave')
  await expect(step.locator('small')).toHaveText('1 results')
  expect(new URLSearchParams(flm.searxSearches[0]).get('engines')).toBe('brave')

  // a later page of it: this engine has no more
  flm.searchPage = 2
  await send(page, 'Any more?')
  const later = lastReply(page).locator('.wstep')
  await expect(later).toContainText('Searches hummingbirds with brave, page 2')
  await expect(later.locator('small')).toHaveText('0 results')
  expect(new URLSearchParams(flm.searxSearches[1]).get('pageno')).toBe('2')
})

test('Settings shows what each search engine answered, and turns one off', async ({
  page,
  appWithSearx: app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  flm.searchCall = 'hummingbirds'
  await page.goto(app)
  await page.getByTitle('Options').click()
  await page.getByRole('button', { name: /Web search/ }).click()
  await send(page, 'Tell me about hummingbirds')
  await expect(lastReply(page).locator('.wstep')).not.toHaveClass(/is-err/)
  expect(flm.searxSearches[0]).not.toContain('engines=')

  await page.goto(app + '/#settings/web-search')
  const card = page.locator('#web-search')
  await expect(card.locator('.status')).toHaveText('Searches go to SearXNG, which asks 3 engines')
  const engine = (name: string) => card.locator('li', { hasText: name }).first()
  await expect(engine('bing')).toContainText('1 result in the last search')
  await expect(engine('duckduckgo')).toContainText("Didn't answer the last search: CAPTCHA")

  const ddg = card.getByRole('switch', { name: 'Turn off duckduckgo', exact: true })
  await ddg.click()
  await expect(
    card.getByRole('switch', { name: 'Turn on duckduckgo', exact: true }),
  ).toHaveAttribute('aria-checked', 'false')
  await expect(card.locator('.status')).toHaveText('Searches go to SearXNG, which asks 2 engines')
  // DuckDuckGo asked directly is another switch, still on
  await expect(card.getByRole('switch', { name: 'Turn off DuckDuckGo', exact: true })).toBeVisible()

  // qwant, which SearXNG has off itself, listed below the others: turned on, Nektar asks it
  const offInSearx = card.getByRole('button', { name: /Off in SearXNG's own settings · 1/ })
  await expect(card.getByRole('switch', { name: 'Turn on qwant', exact: true })).toHaveCount(0)
  await offInSearx.click()
  await card.getByRole('switch', { name: 'Turn on qwant', exact: true }).click()
  await expect(offInSearx).toContainText('1 turned on here')
  await expect(card.locator('.status')).toHaveText('Searches go to SearXNG, which asks 3 engines')

  await page.reload()
  await expect(card.getByRole('switch', { name: 'Turn on duckduckgo', exact: true })).toBeVisible()
  await card.getByRole('button', { name: /Off in SearXNG's own settings/ }).click()
  await expect(card.getByRole('switch', { name: 'Turn off qwant', exact: true })).toBeVisible()
  await page.goto(app)
  await send(page, 'More about hummingbirds')
  await expect.poll(() => flm.searxSearches.length).toBe(2)
  expect(flm.searxSearches[1]).toContain('engines=bing%2Cbrave%2Cqwant')
})

test('an engine asked only when asked for is left out of the other searches', async ({
  page,
  appWithSearx: app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app + '/#settings/web-search')
  const card = page.locator('#web-search')
  const only = card.getByRole('button', { name: 'Only when asked for: brave', exact: true })
  await expect(only).toHaveAttribute('aria-pressed', 'false')
  await only.click()
  await expect(only).toHaveAttribute('aria-pressed', 'true')
  await expect(card.locator('.status')).toHaveText('Searches go to SearXNG, which asks 2 engines')
  // turned off there's nothing to choose, and on again it's as it was
  await card.getByRole('switch', { name: 'Turn off brave', exact: true }).click()
  await expect(only).toHaveCount(0)
  await card.getByRole('switch', { name: 'Turn on brave', exact: true }).click()
  await expect(only).toHaveAttribute('aria-pressed', 'true')
  await page.reload()
  await expect(only).toHaveAttribute('aria-pressed', 'true')

  flm.searchCall = 'hummingbirds'
  await page.goto(app)
  await page.getByTitle('Options').click()
  await page.getByRole('button', { name: /Web search/ }).click()
  await send(page, 'Tell me about hummingbirds')
  await expect.poll(() => flm.searxSearches.length).toBe(1)
  expect(new URLSearchParams(flm.searxSearches[0]).get('engines')).toBe('bing,duckduckgo')
  await expect(answerOf(lastReply(page))).toContainText('Hello there!')

  flm.searchEngine = 'brave'
  await send(page, 'Look on Brave')
  await expect.poll(() => flm.searxSearches.length).toBe(2)
  expect(new URLSearchParams(flm.searxSearches[1]).get('engines')).toBe('brave')
})

test('with DuckDuckGo turned off and no SearXNG, web search is off', async ({ page, app }) => {
  await page.goto(app + '/#settings/web-search')
  const card = page.locator('#web-search')
  await expect(card).toContainText('Not set up')
  await expect(card.locator('.status')).toHaveText('Searches go to DuckDuckGo')
  await card.getByRole('switch', { name: 'Turn off DuckDuckGo', exact: true }).click()
  await expect(card.locator('.status')).toHaveText(
    'Web search is off: nothing that answers is turned on',
  )
  await page.goto(app)
  await page.getByTitle('Options').click()
  await expect(page.getByRole('button', { name: /Web search/ })).toHaveCount(0)
})

test('a file opened that isn’t text shows what it is, not an error', async ({ page, app }) => {
  const url = 'https://stats.example.com/files/all.zip'
  await seedConversations(app, [
    {
      id: 'archive',
      title: 'Archive',
      created: 1,
      messages: [
        { role: 'user', content: 'What is in the archive?' },
        {
          role: 'assistant',
          content: 'It is a zip file; I can download it for code to read.',
          steps: [
            {
              kind: 'open',
              q: '',
              url,
              state: 'ok',
              results: [],
              mime: 'application/zip',
              size: 2_300_000,
            },
          ],
        },
      ],
    },
  ])
  await page.goto(app)
  await openConversation(page, 'Archive')

  const step = lastReply(page).locator('.wstep')
  await expect(step).toHaveClass(/is-ok/)
  await expect(step.locator('span')).toHaveText('Opens all.zip, a file')
  await expect(step.locator('b')).toHaveAttribute('title', url)
  await expect(step.locator('small')).toHaveText('application/zip, 2.2 MB')
})
