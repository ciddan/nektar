// The user's own messages show as Markdown, as replies do: bold, lists, code and formulas read as
// they will to the model. The text stays as it was written: the model gets it, editing shows it,
// and anything that looks like HTML shows as text.
import type { Page } from '@playwright/test'
import { expect, test } from './fixtures'
import { TEXT_MODEL, chooseModel, openConversation, seedConversations, send } from './helpers'

/** A conversation of one question and a short reply. */
const seedQuestion = (app: string, title: string, question: string) =>
  seedConversations(app, [
    {
      id: title.toLowerCase().replaceAll(' ', '-'),
      title,
      created: 1,
      messages: [
        { role: 'user', content: question },
        { role: 'assistant', content: 'Noted.' },
      ],
    },
  ])

/** On a phone the conversation list closes on a choice, so it is opened once. */
async function openOnPhone(page: Page, title: string) {
  await page.getByTitle('Conversations').click()
  await page.locator('.navsession', { hasText: title }).click()
}

test.describe('with the clipboard', () => {
  test.use({ permissions: ['clipboard-read', 'clipboard-write'] })

  test('a question shows its Markdown, and the model gets the text as written', async ({
    page,
    app,
    flm,
  }) => {
    await chooseModel(app, TEXT_MODEL)
    const question = [
      'Please check **this** function:',
      '',
      '- it adds `a` and `b`',
      '- it should return $a + b$',
      '',
      '```js',
      'const add = (a, b) => a + b',
      '```',
      '',
      'Thanks!',
    ].join('\n')
    await page.goto(app)
    await send(page, question)

    const bubble = page.locator('.msg-user')
    await expect(bubble.locator('strong')).toHaveText('this')
    await expect(bubble.locator('li')).toHaveCount(2)
    await expect(bubble.locator('code.inl')).toHaveText(['a', 'b'])
    await expect(bubble.locator('math')).toHaveCount(1)
    await expect(bubble.locator('.codeblock code')).toHaveText('const add = (a, b) => a + b\n')
    await expect(bubble.locator('.codehead')).toContainText('js')
    await expect(bubble.getByText('Thanks!')).toBeVisible()
    // the backticks and dollar signs are gone from the page, not from the text sent
    await expect(bubble).not.toContainText('**')
    await expect.poll(() => flm.requests.length).toBeGreaterThan(0)
    expect(flm.last.messages.at(-1)).toMatchObject({ role: 'user', content: question })

    // the code block's Copy copies the code; the message's Copy, the text as written
    await bubble.locator('.codeblock').getByRole('button', { name: 'Copy' }).click()
    await expect(bubble.locator('.codeblock').getByRole('button', { name: 'Copied' })).toBeVisible()
    expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(
      'const add = (a, b) => a + b\n',
    )
    await page.locator('.turn-user').hover()
    await page.locator('.turn-user').getByTitle('Copy message').click()
    await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe(question)
  })
})

test('an HTML page in a question is a code block, with no preview to open', async ({
  page,
  app,
}) => {
  await seedQuestion(
    app,
    'A page',
    'Why is this blank?\n\n```html\n<!doctype html>\n<html><body><p>Hi</p></body></html>\n```',
  )
  await page.goto(app)
  await openConversation(page, 'A page')
  const question = page.locator('.turn-user')
  await expect(question.locator('.codeblock code')).toContainText('<!doctype html>')
  await expect(question.locator('.artifact-card')).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Open' })).toHaveCount(0)
})

test('HTML in a question shows as text, and makes no element', async ({ page, app }) => {
  await seedQuestion(
    app,
    'Tags',
    'Is <b>not bold</b> right? <img src=x onerror="window.ranOnError = true"> <script>window.ranScript = true</script>',
  )
  await page.goto(app)
  await openConversation(page, 'Tags')
  const text = page.locator('.msg-user__text')
  await expect(text).toContainText('<b>not bold</b>')
  await expect(text).toContainText('<img src=x onerror="window.ranOnError = true">')
  await expect(text).toContainText('<script>window.ranScript = true</script>')
  await expect(text.locator('b, img, script')).toHaveCount(0)
  expect(await page.evaluate(() => 'ranOnError' in window || 'ranScript' in window)).toBe(false)
})

test('plain lines keep their line breaks', async ({ page, app }) => {
  await seedQuestion(app, 'Lines', 'Roses are red\nViolets are blue\nThis has no Markdown')
  await page.goto(app)
  await openConversation(page, 'Lines')
  const text = page.locator('.msg-user__text')
  await expect(text.locator('br')).toHaveCount(2)
  expect(await text.innerText()).toBe('Roses are red\nViolets are blue\nThis has no Markdown')
})

test('editing a question shows its Markdown as written, and it renders again after', async ({
  page,
  app,
}) => {
  await seedQuestion(app, 'To edit', 'Use **this** one')
  await page.goto(app)
  await openConversation(page, 'To edit')
  const question = page.locator('.turn-user')
  await expect(question.locator('strong')).toHaveText('this')
  await question.hover()
  await question.getByTitle('Edit the message').click()
  const box = page.getByRole('textbox', { name: 'Edit the message' })
  await expect(box).toHaveValue('Use **this** one')
  await box.fill('Use *that* one, with `code`')
  await page.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(box).toHaveCount(0)
  await expect(question.locator('em')).toHaveText('that')
  await expect(question.locator('code.inl')).toHaveText('code')
  await expect(question.locator('.msg-user')).toHaveText('Use that one, with code')
})

test('at a desktop width, a short question stays a bubble on the right', async ({ page, app }) => {
  await seedQuestion(app, 'Short', 'Hi')
  await page.goto(app)
  await openConversation(page, 'Short')
  const question = (await page.locator('.msg-user').boundingBox())!
  const reply = (await page.locator('.msg-asst').boundingBox())!
  expect(question.width).toBeLessThan(reply.width / 2)
  expect(question.x).toBeGreaterThan(reply.x + reply.width / 2)
})

test.describe('at a phone width', () => {
  test.use({ viewport: { width: 375, height: 812 } })

  test("a question takes the thread's whole width, as a reply does", async ({ page, app }) => {
    await seedQuestion(app, 'Short', 'Hi')
    await page.goto(app)
    await openOnPhone(page, 'Short')
    const question = (await page.locator('.msg-user').boundingBox())!
    const reply = (await page.locator('.msg-asst').boundingBox())!
    expect(question.x).toBe(reply.x)
    expect(question.width).toBe(reply.width)
  })

  test('long code, a wide table and a long formula stay inside the bubble', async ({
    page,
    app,
  }) => {
    const longLine = 'const total = ' + Array.from({ length: 30 }, (_, k) => `item${k}`).join(' + ')
    const formula = Array.from({ length: 30 }, (_, k) => `x_{${k}}`).join(' + ')
    await seedQuestion(
      app,
      'Wide',
      [
        'Is this right?',
        '',
        '```js',
        longLine,
        '```',
        '',
        '| Name | Count | Where | Next step | Owner | Notes |',
        '|---|---|---|---|---|---|',
        '| Robins | 12 | The back garden | Count them again | Someone | Seen most mornings |',
        '',
        `$$${formula}$$`,
      ].join('\n'),
    )
    await page.goto(app)
    await openOnPhone(page, 'Wide')
    const bubble = page.locator('.msg-user')
    await expect(bubble.locator('.codeblock')).toBeVisible()
    // the right edge of each part, and the frames' widths, in the page as it is laid out
    const sizes = await bubble.evaluate((el) => {
      const [code, wrap, math] = ['.codeblock', '.tablewrap', '.mathblock'].map((selector) =>
        el.querySelector(selector)!,
      )
      return {
        bubble: el.getBoundingClientRect().right,
        thread: el.closest('.thread')!.getBoundingClientRect().right,
        code: code!.getBoundingClientRect().right,
        table: {
          frame: wrap!.clientWidth,
          content: wrap!.scrollWidth,
          right: wrap!.getBoundingClientRect().right,
        },
        formula: {
          frame: math!.clientWidth,
          content: math!.scrollWidth,
          right: math!.getBoundingClientRect().right,
        },
        page: document.documentElement.scrollWidth,
      }
    })
    expect(sizes.page).toBe(375)
    expect(sizes.bubble).toBeLessThanOrEqual(sizes.thread)
    // the code wraps inside its block; the table and the formula scroll in their frames
    expect(sizes.code).toBeLessThanOrEqual(sizes.bubble)
    expect(sizes.table.content).toBeGreaterThan(sizes.table.frame)
    expect(sizes.table.right).toBeLessThanOrEqual(sizes.bubble)
    expect(sizes.formula.content).toBeGreaterThan(sizes.formula.frame)
    expect(sizes.formula.right).toBeLessThanOrEqual(sizes.bubble)
  })
})

test('numbered lists count on: past blank lines between items, and after a code block', async ({
  page,
  app,
}) => {
  await chooseModel(app, TEXT_MODEL)
  const reply = [
    'Steps:',
    '',
    '1. Open the file',
    '',
    '2. Read the chunks',
    '',
    '3. Parse the JSON',
    '',
    'Then run it:',
    '',
    '```bash',
    'python3 read.py',
    '```',
    '',
    '4. Check the output',
    '5. Save the CSV',
    '',
    'Done.',
  ].join('\n')
  await seedConversations(app, [
    {
      id: 'lists',
      title: 'Lists',
      created: 1,
      messages: [
        { role: 'user', content: 'How?' },
        { role: 'assistant', content: reply },
      ],
    },
  ])
  await page.goto(app)
  await openConversation(page, 'Lists')

  const lists = page.locator('.msg-asst ol')
  await expect(lists).toHaveCount(2)
  // one list for the first three, though blank lines part them
  await expect(lists.first().locator('li')).toHaveText([
    'Open the file',
    'Read the chunks',
    'Parse the JSON',
  ])
  await expect(lists.first()).not.toHaveAttribute('start')
  // after the paragraph and the code block, it counts on from 4
  await expect(lists.last()).toHaveAttribute('start', '4')
  await expect(lists.last().locator('li')).toHaveText(['Check the output', 'Save the CSV'])
  // what follows a list after a blank line is its own paragraph
  await expect(page.locator('.msg-asst p', { hasText: 'Then run it:' })).toBeVisible()
  await expect(page.locator('.msg-asst p', { hasText: 'Done.' })).toBeVisible()
})
