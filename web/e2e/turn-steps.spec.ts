// How a reply's steps say how they go, the same for every kind: that a step goes on, how it went,
// why it failed, that the user stopped it (StepLine.svelte, StepDetails.svelte).
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { Locator, Page } from '@playwright/test'
import { podmanState } from './backend'
import { lastReply } from './chat'
import { expect, test } from './fixtures'
import {
  VISION_MODEL,
  openConversation,
  openWork,
  png,
  seedConversations,
  send,
  storeRequest,
} from './helpers'

test.use({ podman: true })

/** Opens a chat whose reply took these steps, and its work. */
async function replyWith(page: Page, app: string, steps: object[]) {
  const reply = { role: 'assistant', content: 'Done.', steps }
  const messages = [{ role: 'user', content: 'Go on.' }, reply]
  await seedConversations(app, [{ id: 'steps', title: 'Steps', created: 1, messages }])
  await page.goto(app)
  await openConversation(page, 'Steps')
  await openWork(lastReply(page))
}

test('a step that is a line has dots while it goes on, then says how it went', async ({
  page,
  app,
}) => {
  const clone = { kind: 'clone', url: 'https://github.com/me/tools', repo: 'me/tools' }
  await replyWith(page, app, [
    { ...clone, state: 'run' },
    { ...clone, state: 'ok', path: '/work/tools', commit: 'a1b2c3d4e5f6', size: 2048 },
    { ...clone, state: 'err', err: 'there is no such repository' },
    { ...clone, state: 'stopped' },
  ])
  const lines = lastReply(page).locator('.wstep')
  await expect(lines.locator('b')).toHaveText(Array(4).fill('me/tools'))
  await expect(lines.nth(0)).toContainText('Clones me/tools')
  await expect(lines.nth(0).locator('small .dots')).toHaveCount(1)
  await expect(lines.nth(1)).toContainText('Cloned me/tools')
  await expect(lines.nth(1).locator('small')).toContainText('at a1b2c3d, ')
  await expect(lines.nth(2)).toContainText("Couldn't clone me/tools")
  await expect(lines.nth(2).locator('small')).toHaveText('there is no such repository')
  await expect(lines.nth(3)).toContainText('Stopped cloning me/tools')
  await expect(lines.nth(3).locator('small')).toHaveText('stopped by you')
  await expect(lines.locator('.dots')).toHaveCount(1)
})

test('a LoRA saved says what the user has to know of it, though nothing failed', async ({
  page,
  app,
}) => {
  const lora = { step: 1000, as: 'mira.safetensors', folder: 'flux' }
  const save = { kind: 'training', action: 'save', jobs: [], overrides: {}, state: 'ok', lora }
  await replyWith(page, app, [save, { ...save, err: 'ComfyUI has to be restarted to see it' }])
  const said = lastReply(page).locator('.wstep small')
  await expect(said).toHaveText([
    'in flux, from step 1000',
    'ComfyUI has to be restarted to see it',
  ])
})

test('a step saved without its state says what was done, as one that is over', async ({
  page,
  app,
}) => {
  // the server reads such a step as of a state it doesn't know, and sends it so
  await replyWith(page, app, [
    { kind: 'clone', url: 'https://github.com/me/tools', repo: 'me/tools' },
    { kind: 'download', url: 'https://example.com/a.csv', name: 'a.csv', mime: 'text/csv' },
  ])
  const lines = lastReply(page).locator('.wstep')
  await expect(lines.nth(0)).toContainText('Cloned me/tools')
  await expect(lines.nth(1)).toContainText('Downloaded a.csv')
  await expect(lines.locator('.dots')).toHaveCount(0)
})

/** Whether a summary's chevron is turned to the right, as it is while closed. */
const turned = (summary: Locator) =>
  summary
    .locator(':scope > .ic')
    .last()
    .evaluate((icon) => getComputedStyle(icon).transform)

test('a step that opens has dots while it goes on, and a chevron that turns down as it opens', async ({
  page,
  app,
}) => {
  const run = { kind: 'run', language: 'python', code: 'print(1)' }
  await replyWith(page, app, [
    { ...run, state: 'run' },
    { ...run, state: 'ok', exit: 0, stdout: '1' },
  ])
  const steps = lastReply(page).locator('details.run')
  await expect(steps.nth(0).locator('summary > .dots')).toHaveCount(1)
  await expect(steps.nth(1).locator('summary > .dots')).toHaveCount(0)

  const summary = steps.nth(1).locator('summary')
  await expect.poll(() => turned(summary)).toBe('matrix(0, -1, 1, 0, 0, 0)')
  await summary.click()
  await expect(steps.nth(1)).toHaveAttribute('open', '')
  await expect.poll(() => turned(summary)).toBe('none')
})

test('the thought is counted once the reply is written, not while the model may think on', async ({
  page,
  app,
  flm,
}) => {
  const podman = podmanState(test.info().outputPath('backend'))
  writeFileSync(join(podman, 'image'), '')
  await storeRequest(app, '/settings', 'PUT', { model: VISION_MODEL, advancedTools: true })
  // runs until the test lets it end
  const crop = png(20, 10).toString('base64')
  flm.runCall = {
    language: 'bash',
    code: `while [ ! -e "${podman}/go" ]; do sleep 0.1; done; echo ${crop} | base64 -d > out/crop.png`,
  }
  flm.thinkBeforeTools = 'Crop it first.'
  await page.goto(app)
  await send(page, 'Crop it.')
  const head = lastReply(page).locator('.work__head')
  await expect(lastReply(page).locator('.thought')).toHaveCount(1)
  await expect(head).toContainText('Working')
  await expect(head).toContainText('1 step')
  await expect(head).not.toContainText('characters of thought')
  writeFileSync(join(podman, 'go'), '')
  await expect(head).toContainText('Worked for')
  await expect(head).toContainText('characters of thought')
})
