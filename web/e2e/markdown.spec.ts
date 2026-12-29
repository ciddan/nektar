// Markdown in messages, through markdown-it: CommonMark with tables, strikethrough, links and
// math, as chat needs it (line breaks kept, no pictures, links open outside), and code blocks
// highlighted by their language, in replies, questions and reasoning alike.
import type { Page } from '@playwright/test'
import { answerOf, questionsIn, repliesIn } from './chat'
import { expect, test } from './fixtures'
import { TEXT_MODEL, chooseModel, openConversation, seedConversations, send } from './helpers'

/** A conversation of one question and its reply, opened. */
async function showReply(page: Page, app: string, reply: string, extra: object = {}) {
  await seedConversations(app, [
    {
      id: 'md',
      title: 'Markdown',
      created: 1,
      messages: [
        { role: 'user', content: 'Show me' },
        { role: 'assistant', content: reply, ...extra },
      ],
    },
  ])
  await page.goto(app)
  await openConversation(page, 'Markdown')
  return answerOf(repliesIn(page)).last()
}

test('headings, quotes, rules, nested lists and emphasis follow CommonMark', async ({
  page,
  app,
}) => {
  const reply = await showReply(
    page,
    app,
    [
      '##### Small heading',
      '',
      '> A quote',
      '> on two lines',
      '',
      '---',
      '',
      '- one',
      '  - nested',
      '- two',
      '  continued',
      '',
      '3. three',
      '4. four',
      '',
      '_em_ and __strong__ and ~~gone~~ and \\*not em\\*',
      '',
      'Inline `**x** and *y*` stays as written.',
    ].join('\n'),
  )
  await expect(reply.locator('h6.mdh')).toHaveText('Small heading')
  await expect(reply.locator('blockquote')).toContainText('A quote')
  await expect(reply.locator('blockquote br')).toHaveCount(1)
  await expect(reply.locator('hr')).toHaveCount(1)
  await expect(reply.locator('ul ul > li')).toHaveText('nested')
  // the item that wraps stays one item of the same list
  await expect(reply.locator('ul:not(li ul) > li')).toHaveCount(2)
  await expect(reply.locator('ul:not(li ul) > li').nth(1)).toContainText('continued')
  await expect(reply.locator('ol')).toHaveAttribute('start', '3')
  await expect(reply.locator('em')).toHaveText('em')
  await expect(reply.locator('strong')).toHaveText('strong')
  await expect(reply.locator('s')).toHaveText('gone')
  await expect(reply).toContainText('*not em*')
  await expect(reply.locator('code.inl')).toHaveText('**x** and *y*')
})

test('a table needs its divider line, and keeps its alignment', async ({ page, app }) => {
  const reply = await showReply(
    page,
    app,
    ['| a | b |', '| no divider |', '', '| Left | Right |', '|:--|--:|', '| x | 1 |'].join('\n'),
  )
  await expect(reply.locator('table')).toHaveCount(1)
  await expect(reply).toContainText('| a | b |')
  await expect(reply.locator('.tablewrap td').nth(1)).toHaveText('1')
  expect(
    await reply
      .locator('.tablewrap td')
      .nth(1)
      .evaluate((td) => getComputedStyle(td).textAlign),
  ).toBe('right')
})

test('web addresses are links that open outside; scripts and pictures are not', async ({
  page,
  app,
}) => {
  const fetched: string[] = []
  page.on('request', (request) => {
    if (request.url().includes('example.com')) fetched.push(request.url())
  })
  const reply = await showReply(
    page,
    app,
    [
      'See https://example.com/page for more.',
      '',
      '[click](javascript:alert(1)) and main.rs',
      '',
      '![a picture](https://example.com/x.png)',
    ].join('\n'),
  )
  const link = reply.locator('a[href="https://example.com/page"]')
  await expect(link).toHaveAttribute('target', '_blank')
  await expect(link).toHaveAttribute('rel', 'noopener')
  await expect(reply).toContainText('[click](javascript:alert(1)) and main.rs')
  // a picture is a link to its address, never fetched
  await expect(reply.locator('img')).toHaveCount(0)
  await expect(reply.locator('a[href="https://example.com/x.png"]')).toHaveText('a picture')
  await expect(reply.locator('a')).toHaveCount(2)
  expect(fetched).toEqual([])
})

test('formulas in a line and on lines of their own; prices stay text', async ({ page, app }) => {
  const reply = await showReply(
    page,
    app,
    [
      'Inline $x^2$ and \\(y_1\\), but $5 and $10 are prices.',
      '',
      '$$',
      '\\frac{a}{b}',
      '$$',
      '',
      '\\[ z = 1 \\]',
      '',
      '\\begin{align} a &= b \\end{align}',
    ].join('\n'),
  )
  await expect(reply.locator('math')).toHaveCount(5)
  await expect(reply.locator('math[display="block"]')).toHaveCount(3)
  await expect(reply).toContainText('$5 and $10 are prices.')
})

test.describe('code blocks', () => {
  test.use({ permissions: ['clipboard-read', 'clipboard-write'] })

  test('are highlighted by language, and Copy copies the code as written', async ({
    page,
    app,
  }) => {
    const reply = await showReply(
      page,
      app,
      [
        '```js',
        'const greeting = "hello" // say it',
        '```',
        '',
        '~~~py',
        "print('hi')",
        '~~~',
        '',
        '```brainfuck',
        '++>-',
        '```',
        '',
        '```',
        'no language',
        '```',
        '',
        '```html',
        '<script>window.ranScript = true</script>',
        '```',
        '',
        'Inline ```js not a block``` here.',
      ].join('\n'),
    )
    const blocks = reply.locator('.codeblock')
    await expect(blocks).toHaveCount(5)
    await expect(blocks.nth(0).locator('.hljs-keyword')).toHaveText('const')
    await expect(blocks.nth(0).locator('.hljs-string')).toHaveText('"hello"')
    await expect(blocks.nth(0).locator('.hljs-comment')).toHaveText('// say it')
    await expect(blocks.nth(1).locator('.hljs-string')).toHaveText("'hi'")
    await expect(blocks.nth(1).locator('.codehead')).toContainText('py')
    // a language it doesn't know, and none: plain text
    await expect(blocks.nth(2).locator('code')).toHaveText('++>-\n')
    await expect(blocks.nth(2).locator('[class^="hljs-"]')).toHaveCount(0)
    await expect(blocks.nth(3).locator('[class^="hljs-"]')).toHaveCount(0)
    // HTML in a code block is highlighted text, never an element
    await expect(blocks.nth(4).locator('.hljs-name').first()).toHaveText('script')
    await expect(reply.locator('script')).toHaveCount(0)
    expect(await page.evaluate(() => 'ranScript' in window)).toBe(false)
    await expect(reply.locator('code.inl')).toHaveText('js not a block')

    await blocks.nth(0).getByRole('button', { name: 'Copy' }).click()
    await expect(blocks.nth(0).getByRole('button', { name: 'Copied' })).toBeVisible()
    expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(
      'const greeting = "hello" // say it\n',
    )
  })
})

test('a code block in a list item is highlighted, without Copy', async ({ page, app }) => {
  const reply = await showReply(
    page,
    app,
    ['1. Run this:', '   ```bash', '   echo "hi"', '   ```', '2. Done.'].join('\n'),
  )
  const block = reply.locator('li .codeblock')
  await expect(block.locator('.hljs-built_in')).toHaveText('echo')
  await expect(block.locator('.hljs-string')).toHaveText('"hi"')
  await expect(block.getByRole('button')).toHaveCount(0)
  await expect(reply.locator('ol > li')).toHaveCount(2)
})

test('code in a question and in reasoning is highlighted as in a reply', async ({ page, app }) => {
  await seedConversations(app, [
    {
      id: 'both',
      title: 'Both',
      created: 1,
      messages: [
        { role: 'user', content: 'Why?\n\n```rust\nfn main() {}\n```' },
        {
          role: 'assistant',
          content: 'Because.',
          reasoning: 'Look at it:\n\n```rust\nlet x = 1;\n```',
        },
      ],
    },
  ])
  await page.goto(app)
  await openConversation(page, 'Both')
  await expect(questionsIn(page).locator('.codeblock .hljs-keyword')).toHaveText('fn')
  await expect(page.locator('.thinking__body .codeblock .hljs-keyword')).toHaveText('let')
})

test('a web page in a reply can be opened only once its code block is closed', async ({
  page,
  app,
}) => {
  const html = '```html\n<!doctype html>\n<html><body>Hi</body></html>'
  await seedConversations(app, [
    {
      id: 'open',
      title: 'Open fence',
      created: 1,
      messages: [
        { role: 'user', content: 'A page?' },
        { role: 'assistant', content: html },
      ],
    },
    {
      id: 'closed',
      title: 'Closed fence',
      created: 2,
      messages: [
        { role: 'user', content: 'A page?' },
        { role: 'assistant', content: html + '\n```\n\nThere.' },
      ],
    },
  ])
  await page.goto(app)
  await openConversation(page, 'Open fence')
  await expect(repliesIn(page).locator('.codeblock')).toHaveCount(1)
  await expect(page.locator('.artifact-card')).toHaveCount(0)
  await openConversation(page, 'Closed fence')
  await expect(repliesIn(page)).toContainText('There.')
  await expect(page.locator('.artifact-card')).toHaveCount(1)
})

test('citations link to the sources, but not inside code', async ({ page, app }) => {
  const reply = await showReply(
    page,
    app,
    'Bees dance [1], and more [1, 2]. Code `[1]` stays; [9] has no source.',
    {
      sources: [
        { url: 'https://example.com/bees', title: 'Bees' },
        { url: 'https://example.com/hives', title: 'Hives' },
      ],
    },
  )
  const cites = reply.locator('a.cite')
  await expect(cites).toHaveText(['1', '1', '2'])
  await expect(cites.first()).toHaveAttribute('href', 'https://example.com/bees')
  await expect(cites.first()).toHaveAttribute('title', 'Bees')
  await expect(reply.locator('code.inl')).toHaveText('[1]')
  await expect(reply).toContainText('[9] has no source.')
})

test('a code block being written is highlighted as it grows, and whole at the end', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  const lines = Array.from({ length: 60 }, (_, k) => `const value${k} = "text ${k}"\n`)
  flm.replyPieces = ['Here:\n\n```js\n', ...lines, '```\n\nDone.']
  flm.hold(30)
  await page.goto(app)
  await send(page, 'Write some code')
  const block = repliesIn(page).locator('.codeblock')
  // highlighted while still growing, with the newest lines after the highlighted part
  await expect(block.locator('.hljs-keyword').first()).toHaveText('const')
  expect(await repliesIn(page).textContent()).not.toContain('Done.')
  flm.release()
  await expect(repliesIn(page)).toContainText('Done.')
  await expect(block.locator('.hljs-keyword')).toHaveCount(60)
  await expect(block.locator('.hljs-string')).toHaveCount(60)
  await expect(block.locator('code')).toHaveText(lines.join(''))
})
