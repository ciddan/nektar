// A reply that took steps shows its work in a panel above its answer: each round in the order it
// was done (what the model thought, what it said, the steps it took), open while the reply is
// written and closed to its head once it is. A reply saved before rounds were kept shows its
// work as one round, and all its text as the answer.
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { Locator } from '@playwright/test'
import { podmanState } from './backend'
import { expect, test } from './fixtures'
import {
  TEXT_MODEL,
  VISION_MODEL,
  chooseModel,
  lastReply,
  openConversation,
  png,
  seedConversations,
  savedMessages,
  send,
  storeRequest,
} from './helpers'
import { repliesSaved, settingsSaved } from './saved'

test.use({ podman: true })

/** the stand-in podman's state, for the backend the `app` fixture started */
const state = (name: string) => join(podmanState(test.info().outputPath('backend')), name)

/** The reply's work, its rounds in order, and its answer under the panel. */
function parts(reply: Locator) {
  const work = reply.locator('details.work')
  return {
    work,
    head: work.locator('summary.work__head'),
    rounds: work.locator('.round'),
    answer: reply.locator(':scope > .md'),
  }
}

/** What the open panel's rounds hold, in order: their thoughts' labels, what they said, their
 * steps' first lines. */
async function expectRounds(reply: Locator) {
  const { rounds } = parts(reply)
  await expect(rounds).toHaveCount(3)
  const first = rounds.nth(0)
  await expect(first.locator('.thought summary')).toContainText('Thought')
  await expect(first.locator('.said')).toHaveText('Let me crop it.')
  await expect(first.locator('details.run summary')).toContainText('Ran a shell script')
  await expect(first.locator('details.run')).toHaveClass(/is-err/)
  await expect(first.locator('.why-line')).toHaveText('the crop went wrong')
  const second = rounds.nth(1)
  await expect(second.locator('.said')).toHaveText('Now let me look at it.')
  await expect(second.locator('.wstep.view span').first()).toHaveText('Looked at crop.png')
  // the thinking before the answer, a round of its own
  const last = rounds.nth(2)
  await expect(last.locator('.thought summary')).toContainText('Thought')
  await expect(last.locator('.said, .steps')).toHaveCount(0)
}

test('the work shows in order in a panel while written, and closes above the answer', async ({
  page,
  app,
  flm,
}) => {
  writeFileSync(state('image'), '')
  await storeRequest(app, '/settings', 'PUT', { model: VISION_MODEL, advancedTools: true })
  const crop = png(20, 10)
  flm.runCall = {
    language: 'bash',
    code: `echo ${crop.toString('base64')} | base64 -d > out/crop.png\necho the crop went wrong >&2; exit 2`,
  }
  flm.viewCall = { path: '/work/out/crop.png' }
  flm.thinkBeforeTools = 'Crop it first, then look.'
  flm.sayBeforeTools = { run: 'Let me crop it.', view_image: 'Now let me look at it.' }
  await page.goto(app)
  await send(page, 'Crop it.')

  // while written: open, saying what the model does now
  const reply = lastReply(page)
  const { work, head, answer } = parts(reply)
  await expect(work).toHaveAttribute('open', '')
  await expect(head).toContainText('Working')
  await expect(work.locator('.work__now')).toBeVisible()
  // the first round's text, said before its step, is in the panel and not the answer
  await expect(work.locator('.round .said').first()).toHaveText('Let me crop it.')

  // written: closed to its head, the answer alone under it
  await expect(answer).toHaveText('Hello there!')
  await expect(work).not.toHaveAttribute('open')
  await expect(work.locator('.work__now')).toHaveCount(0)
  await expect(head).toContainText(/Worked for \d+ s/)
  await expect(head).toContainText('2 rounds')
  await expect(head).toContainText('2 steps')
  await expect(head.locator('.failed')).toHaveText('1 failed')
  await expect(head.locator('.pips i')).toHaveCount(2)
  await expect(head.locator('.pips i').first()).toHaveClass(/is-err/)

  await head.click()
  await expect(work).toHaveAttribute('open', '')
  await expectRounds(reply)
  // a thought opens to what the model thought
  await parts(reply).rounds.nth(0).locator('.thought summary').click()
  await expect(parts(reply).rounds.nth(0).locator('.thought__body')).toHaveText(
    'Crop it first, then look.',
  )

  // through a reload, as saved: the rounds where they were
  await repliesSaved(app, 'Crop it.')
  await page.reload()
  await openConversation(page, 'Crop it.')
  const saved = parts(lastReply(page))
  await expect(saved.answer).toHaveText('Hello there!')
  await expect(saved.work).not.toHaveAttribute('open')
  await saved.head.click()
  await expectRounds(lastReply(page))

  // an edited reply's text is its answer alone: its rounds were where the old text was
  await lastReply(page).hover()
  await page.getByTitle('Edit the reply').click()
  await page.locator('.msg-asst textarea').fill('Cropped, and it looks right.')
  await page.getByRole('button', { name: 'Save' }).click()
  await expect(saved.answer).toHaveText('Cropped, and it looks right.')
  await expect
    .poll(() => savedMessages(app, 'Crop it.'))
    .toContainEqual(expect.objectContaining({ content: 'Cropped, and it looks right.' }))
  await page.reload()
  await openConversation(page, 'Crop it.')
  await expect(parts(lastReply(page)).answer).toHaveText('Cropped, and it looks right.')
  await expect(parts(lastReply(page)).head).toContainText('2 steps')
})

test('Continue goes on with a stopped reply’s work, in the same reply', async ({
  page,
  app,
  flm,
}) => {
  writeFileSync(state('image'), '')
  await storeRequest(app, '/settings', 'PUT', { model: TEXT_MODEL, advancedTools: true })
  await seedConversations(app, [
    {
      id: 'stopped',
      title: 'Stopped turn',
      created: 1,
      messages: [
        { role: 'user', content: 'Count the files.' },
        {
          role: 'assistant',
          reasoning: 'List them first.',
          content: 'Let me list them.\n\n',
          steps: [
            { kind: 'run', language: 'bash', code: 'ls', state: 'ok', exit: 0, stdout: 'a b c' },
          ],
          rounds: [{ reasoning: 16, content: 17, steps: 1 }],
          finish: 'aborted',
        },
      ],
    },
  ])
  await page.goto(app)
  await openConversation(page, 'Stopped turn')
  const reply = lastReply(page)
  await expect(reply).toContainText('Stopped.')
  await reply.getByRole('button', { name: 'Continue' }).click()

  const { head, answer } = parts(reply)
  await expect(answer).toHaveText('Hello there!')
  await expect(reply).not.toContainText('Stopped.')
  await expect(reply.getByRole('button', { name: 'Continue' })).toHaveCount(0)
  await expect(page.locator('.msg-asst')).toHaveCount(1)
  await expect(head).toContainText('1 step')
  // the model had its work so far, ending with what the call gave, and the tools it had
  const turn = flm.requests.find((r) => r.tools)!
  expect(turn.messages.map((m) => m.role).slice(-3)).toEqual(['user', 'assistant', 'tool'])
  expect(String(turn.messages.at(-1)!.content)).toContain('a b c')
})

test('a note the model wrote of its work opens from its step', async ({ page, app }) => {
  const run = { kind: 'run', language: 'bash', code: 'ls', state: 'ok', exit: 0 }
  const note = '1. **Task:** count the files.\n2. `ls` gave 3.'
  await seedConversations(app, [
    {
      id: 'noted',
      title: 'Noted turn',
      created: 1,
      messages: [
        { role: 'user', content: 'Count the files.' },
        {
          role: 'assistant',
          content: 'There are 3 files.',
          steps: [run, { kind: 'compact', how: 'noted', state: 'ok', note }, run],
          rounds: [1, 3].map((steps) => ({ reasoning: 0, content: 0, steps })),
          finish: 'stop',
        },
      ],
    },
  ])
  await page.goto(app)
  await openConversation(page, 'Noted turn')
  const { work, head } = parts(lastReply(page))
  await head.click()
  await expect(work).toContainText('Wrote a note of its work so far')
  const written = work.locator('details.note')
  await expect(written.locator('strong')).toBeHidden()
  await written.locator('summary').click()
  await expect(written.locator('strong')).toHaveText('Task:')
  await expect(written.locator('code')).toHaveText('ls')
})

test('a reply saved before rounds were kept shows its work as one round, its text as the answer', async ({
  page,
  app,
}) => {
  await seedConversations(app, [
    {
      id: 'old',
      title: 'Old turn',
      created: 1,
      messages: [
        { role: 'user', content: 'Count the files.' },
        {
          role: 'assistant',
          reasoning: 'List them first.\n\nThen count.',
          content: 'Let me list them.\n\nThere are 3 files.',
          steps: [
            { kind: 'run', language: 'bash', code: 'ls', state: 'ok', exit: 0, stdout: 'a b c' },
            { kind: 'run', language: 'bash', code: 'ls | wc -l', state: 'ok', exit: 0 },
          ],
          finish: 'stop',
        },
      ],
    },
  ])
  await page.goto(app)
  await openConversation(page, 'Old turn')

  const { work, head, rounds, answer } = parts(lastReply(page))
  await expect(answer).toContainText('Let me list them.')
  await expect(answer).toContainText('There are 3 files.')
  await expect(work).not.toHaveAttribute('open')
  await expect(head).toContainText('2 steps')
  await expect(head).not.toContainText('rounds')
  await expect(head).not.toContainText('Worked for')
  await head.click()
  await expect(rounds).toHaveCount(1)
  await expect(rounds.locator('.thought summary')).toContainText('Thought')
  await expect(rounds.locator('details.run')).toHaveCount(2)
  await expect(rounds.locator('.said')).toHaveCount(0)
})

test('a reply without steps keeps its reasoning block, and no panel', async ({ page, app }) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app)
  await send(page, 'Hello')
  const reply = lastReply(page)
  await expect(reply.locator(':scope > .md')).toHaveText('Hello there!')
  await expect(reply.locator('details.thinking')).toHaveCount(1)
  await expect(reply.locator('details.work')).toHaveCount(0)
})

/** The reply's work and text as the page lays them out, in order: a stretch of work as what its
 * head says, a text as itself. */
function layout(reply: Locator) {
  return reply
    .locator(':scope > details.work, :scope > .md')
    .evaluateAll((parts) =>
      parts.map((part) =>
        part.matches('details.work')
          ? `[${part.querySelector('summary')?.textContent?.replace(/\s+/g, ' ').trim()}]`
          : (part.textContent?.trim() ?? ''),
      ),
    )
}

test('chosen in the top bar, the work shows between the text, which stays where it was written', async ({
  page,
  app,
  flm,
}) => {
  writeFileSync(state('image'), '')
  await storeRequest(app, '/settings', 'PUT', { model: VISION_MODEL, advancedTools: true })
  const crop = png(20, 10)
  flm.runCall = {
    language: 'bash',
    code: `echo ${crop.toString('base64')} | base64 -d > out/crop.png\necho the crop went wrong >&2; exit 2`,
  }
  flm.viewCall = { path: '/work/out/crop.png' }
  flm.thinkBeforeTools = 'Crop it first, then look.'
  flm.sayBeforeTools = { run: 'Let me crop it.', view_image: 'Now let me look at it.' }
  await page.goto(app)
  await send(page, 'Hello')
  await expect(lastReply(page).locator(':scope > .md')).toHaveText('Hello there!')
  await page.getByTitle('How replies show their work').click()
  await page.getByRole('menuitemradio', { name: /Between the text/ }).click()
  // the menu closes on a choice, which it keeps
  const chosen = page.getByRole('menuitemradio', { name: /Between the text/, includeHidden: true })
  await expect(chosen).toHaveAttribute('aria-checked', 'true')
  await send(page, 'Crop it.')

  // while written: the text is never in a panel, and the newest stretch is open, saying what
  // the model does now
  const reply = lastReply(page)
  const stretches = reply.locator(':scope > details.work.stretch')
  await expect(reply.locator(':scope > .md').first()).toHaveText('Let me crop it.')
  await expect(stretches.last()).toHaveAttribute('open', '')
  await expect(stretches.last().locator('.work__head')).toContainText('Working')
  await expect(reply.locator('.work__now')).toHaveCount(1)
  await expect(reply.locator('.said')).toHaveCount(0)

  // written: each text where it was, a closed stretch of work between each two, and the turn's
  // counts under the answer
  await expect(reply.locator(':scope > .md').last()).toHaveText('Hello there!')
  await expect(stretches).toHaveCount(3)
  for (const stretch of await stretches.all()) await expect(stretch).not.toHaveAttribute('open')
  const expectLayout = async () => {
    const shown = lastReply(page)
    await expect
      .poll(() => layout(shown))
      .toEqual([
        expect.stringMatching(/^\[\d+ characters of thought\]$/),
        'Let me crop it.',
        expect.stringMatching(/^\[1 step 1 failed \d+ characters of thought\]$/),
        'Now let me look at it.',
        expect.stringMatching(/^\[1 step \d+ characters of thought\]$/),
        'Hello there!',
      ])
    const totals = shown.locator('.work-totals')
    await expect(totals).toContainText(/Worked for \d+ s/)
    await expect(totals).toContainText('2 rounds')
    await expect(totals).toContainText('2 steps')
    await expect(totals.locator('.failed')).toHaveText('1 failed')
  }
  await expectLayout()
  // a stretch opens to its steps in place
  await stretches.nth(1).locator('.work__head').click()
  await expect(stretches.nth(1).locator('.why-line')).toHaveText('the crop went wrong')

  // through a reload, as saved, with the choice kept (the chat is named for its first message)
  await repliesSaved(app, 'Hello', 2)
  await settingsSaved(app, { workView: 'between' })
  await page.reload()
  await openConversation(page, 'Hello')
  await expectLayout()

  // back to one panel: the answer alone under it
  await page.getByTitle('How replies show their work').click()
  await page.getByRole('menuitemradio', { name: /In one panel/ }).click()
  const { work, answer } = parts(lastReply(page))
  await expect(work).toHaveCount(1)
  await expect(work).not.toHaveClass(/stretch/)
  await expect(answer).toHaveText('Hello there!')
  await expect(lastReply(page).locator('.work-totals')).toHaveCount(0)
})

test('a call that was cut off or could not be read shows as a step that did not run', async ({
  page,
  app,
}) => {
  await seedConversations(app, [
    {
      id: 'unread',
      title: 'Unread calls',
      created: 1,
      messages: [
        { role: 'user', content: 'Write the script.' },
        {
          role: 'assistant',
          content: 'Here it is.',
          steps: [
            { kind: 'unread', tool: 'run', chars: 31000, cut_off: true, state: 'err' },
            {
              kind: 'unread',
              tool: 'search',
              chars: 8,
              cut_off: false,
              state: 'err',
              err: 'key must be a string at line 1 column 2',
            },
          ],
          finish: 'stop',
        },
      ],
    },
  ])
  await page.goto(app)
  await openConversation(page, 'Unread calls')

  const { head, rounds } = parts(lastReply(page))
  await expect(head).toContainText('2 steps')
  await head.click()
  const steps = rounds.locator('.wstep')
  await expect(steps).toHaveText([
    /A call to run was cut off\s+not run: the output limit was reached after 31[,.\s]000\s+characters/,
    /A call to search couldn't be read\s+not run: key must be a string at line 1 column 2/,
  ])
  await expect(steps.first()).toHaveClass(/is-err/)
})
