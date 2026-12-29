// The notes Nektar leaves in a chat when something that went on after a reply is over
// (ThreadNote.svelte): of a picture made in the background, and of a training.
import { expect, test } from './fixtures'
import { openConversation, seedConversations } from './helpers'

test('a note says what became of it, why, and what is left', async ({ page, app }) => {
  const image = {
    kind: 'image',
    skill: 'Paint',
    file: 'kalmar.json',
    slots: {},
    state: 'err',
    err: 'ComfyUI ran out of memory',
  }
  const train = {
    kind: 'training',
    action: 'train',
    ask: 'a',
    jobs: [],
    overrides: {},
    state: 'ok',
  }
  const note = { role: 'user', content: 'x', about: 'm1' }
  const training = { ...note, event: 'training', step: 1 }
  const messages = [
    { role: 'user', content: 'Paint it, then train on it.' },
    { role: 'assistant', content: 'On it.', finish: 'stop', steps: [image, train] },
    { ...note, event: 'picture', step: 0, state: 'err' },
    {
      ...training,
      state: 'ok',
      what: 'checkpoint',
      said: 'mira is at step 500.',
      left: 'About 2 hours left.',
    },
    { ...training, state: 'err', what: 'failed', said: 'mira failed.', why: 'The disk was full.' },
  ]
  await seedConversations(app, [{ id: 'notes', title: 'Notes', created: 1, messages }])
  await page.goto(app)
  await openConversation(page, 'Notes')
  const notes = page.getByRole('note')
  await expect(notes).toHaveCount(3)
  await expect(notes.nth(0)).toContainText("The picture couldn't be made")
  await expect(notes.nth(0)).toContainText('ComfyUI ran out of memory')
  await expect(notes.nth(1)).toContainText('mira is at step 500.')
  await expect(notes.nth(1)).toContainText('About 2 hours left.')
  await expect(notes.nth(2)).toContainText('mira failed.')
  await expect(notes.nth(2)).toContainText('The disk was full.')
})
