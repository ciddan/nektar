// Documents: what the user keeps for the model to read, each a JSON object under a type and a
// topic, with files. The page edits a copy and saves versions; any version can be brought back.
// The model searches and reads them in an answer, and the reply's step opens the one it read.
import { readFile } from 'node:fs/promises'
import { answerOf, lastReply } from './chat'
import { expect, test } from './fixtures'
import { TEXT_MODEL, chooseModel, openWork, png, send, storeRequest } from './helpers'

const JENNY = {
  document_type: 'character_bible',
  topic: 'Jenny',
  document: { aliases: ['Jen'], look: 'red hair', prompting: { tags: '1girl, red hair' } },
  files: [],
}

test('a document is written from its fields, saved as versions, and one is brought back', async ({
  page,
  app,
}) => {
  await page.goto(app + '#documents')
  await page.getByRole('button', { name: 'New document' }).click()
  const dialog = page.getByRole('dialog', { name: 'New document' })
  await dialog.getByLabel('Type').fill('Character bible')
  await dialog.getByLabel('Topic').fill('Jenny')
  await dialog.getByRole('button', { name: 'Make it' }).click()

  const editor = page.getByRole('region', { name: 'Document editor' })
  await expect(editor.getByLabel('Type')).toHaveValue('character_bible')
  await editor.getByLabel("New field's name").fill('look')
  await editor.getByRole('button', { name: 'Add field' }).click()
  await editor.getByLabel('look', { exact: true }).fill('red hair')
  await editor.getByLabel("New field's name").fill('outfits')
  await editor.getByLabel("New field's kind").selectOption('list')
  await editor.getByRole('button', { name: 'Add field' }).click()
  await editor.getByRole('button', { name: 'Add to outfits' }).click()
  await editor.getByLabel('outfits 1', { exact: true }).fill('flight suit')
  await expect(editor).toContainText('Not saved yet')
  await editor.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(editor).toContainText('Saved as version 2.')

  await editor.getByLabel('look', { exact: true }).fill('blue hair')
  await editor.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(editor).toContainText('Saved as version 3.')
  const saved = await (await storeRequest(app, '/documents')).json()
  const stored = await (await storeRequest(app, '/documents/' + saved[0].id)).json()
  expect(stored.document).toEqual({ look: 'blue hair', outfits: ['flight suit'] })

  // the history says what changed, and brings back version 2
  await editor.getByRole('tab', { name: /History/ }).click()
  const versions = editor.getByRole('list', { name: 'Versions' })
  await expect(versions.locator('li.history__version').first()).toContainText(
    '$.look red hair → blue hair',
  )
  await versions
    .locator('li.history__version', { hasText: 'Version 2' })
    .getByRole('button', { name: 'Restore' })
    .click()
  await expect(editor).toContainText('Version 2 is back, as version 4.')
  await editor.getByRole('tab', { name: 'Fields' }).click()
  await expect(editor.getByLabel('look', { exact: true })).toHaveValue('red hair')

  // the JSON itself: not saved while it isn't a document
  await editor.getByRole('tab', { name: 'JSON' }).click()
  const json = editor.getByLabel(/^JSON/)
  await json.fill('{"look": ')
  await expect(editor.getByRole('alert')).toContainText("isn't JSON yet")
  await expect(editor.getByRole('button', { name: 'Save', exact: true })).toBeDisabled()
  // on another tab it still says why Save waits, and the text stays to be finished
  await editor.getByRole('tab', { name: 'Fields' }).click()
  await expect(editor.getByRole('alert')).toContainText("The JSON tab's text isn't JSON yet")
  await expect(editor.getByRole('button', { name: 'Save', exact: true })).toBeDisabled()
  await editor.getByRole('tab', { name: 'JSON' }).click()
  await expect(json).toHaveValue('{"look": ')
  await json.fill('{"look": "green hair", "aliases": ["Jen"]}')
  await editor.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(editor).toContainText('Saved as version 5.')
  await expect(page.getByRole('region', { name: 'Documents' })).toContainText('also Jen')

  // a new document of the type starts with its fields, empty
  await page.getByRole('button', { name: 'New document' }).click()
  await dialog.getByLabel('Topic').fill('Cibsalao')
  await dialog.getByRole('button', { name: 'Make it' }).click()
  await expect(editor.getByLabel('Topic')).toHaveValue('Cibsalao')
  await editor.getByRole('tab', { name: 'Fields' }).click()
  await expect(editor.getByLabel('look', { exact: true })).toHaveValue('')
})

test('a type’s documents are exported with their files and imported again', async ({
  page,
  app,
}) => {
  await page.goto(app + '#documents')
  await page.getByRole('button', { name: 'New document' }).click()
  const dialog = page.getByRole('dialog', { name: 'New document' })
  await dialog.getByLabel('Type').fill('character_bible')
  await dialog.getByLabel('Topic').fill('Jenny')
  await dialog.getByRole('button', { name: 'Make it' }).click()
  const editor = page.getByRole('region', { name: 'Document editor' })
  const files = editor.getByRole('region', { name: 'Files' })
  await files.getByLabel('Files to add').setInputFiles({
    name: 'face.png',
    mimeType: 'image/png',
    buffer: png(),
  })
  await files.getByLabel('What face.png is').fill('her face, front on')
  await editor.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(editor).toContainText('Saved as version 2.')

  const list = page.getByRole('region', { name: 'Documents' })
  const download = page.waitForEvent('download')
  await list.getByRole('button', { name: 'Export the character_bible documents' }).click()
  const zip = await download
  expect(zip.suggestedFilename()).toBe('character_bible-documents.zip')
  expect(zip.url()).toBe(`${app}/store/document-types/character_bible/export`)
  const bytes = await readFile(await zip.path())

  await editor.getByRole('button', { name: 'Delete' }).click()
  await page
    .getByRole('dialog', { name: /Delete Jenny/ })
    .getByRole('button', { name: 'Delete document' })
    .click()
  await expect(page.getByRole('heading', { name: 'Documents' })).toBeVisible()

  const chooser = page.waitForEvent('filechooser')
  await page.getByRole('button', { name: 'Import documents' }).click()
  await (await chooser).setFiles({ name: 'docs.zip', mimeType: 'application/zip', buffer: bytes })
  await expect(list).toContainText('Imported character_bible: 1 added.')
  await expect(editor.getByLabel('Topic')).toHaveValue('Jenny')
  await expect(files.getByLabel('What face.png is')).toHaveValue('her face, front on')
})

test('the model reads a document in an answer, and its step opens it', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await storeRequest(app, '/documents/j', 'PUT', JENNY)
  await storeRequest(app, '/settings', 'PUT', { model: TEXT_MODEL, documentsReadChars: 1000 })
  flm.documentCall = { document_type: 'character_bible', topic: 'Jen', path: '$.prompting' }
  await page.goto(app)
  await send(page, 'Prompt for Jenny')
  await expect(answerOf(lastReply(page))).toHaveText('Hello there!')

  const answer = flm.last.messages.filter((m) => m.role === 'tool').at(-1)
  expect(answer?.content).toContain('The character_bible "Jenny" (version 1), at $.prompting:')
  expect(answer?.content).toContain('"tags": "1girl, red hair"')
  const offered = flm.last.tools?.map((t) => t.function.name)
  expect(offered).toEqual(expect.arrayContaining(['find_documents', 'read_document']))

  const reply = lastReply(page)
  await openWork(reply)
  const step = reply.locator('.wstep', { hasText: 'Reads' })
  await expect(step).toContainText('Reads Jenny character_bible, $.prompting')
  await expect(step).toContainText('version 1')
  await step.getByRole('button', { name: 'Jenny' }).click()
  await expect(page).toHaveURL(/#documents$/)
  const editor = page.getByRole('region', { name: 'Document editor' })
  await expect(editor.getByLabel('Topic')).toHaveValue('Jenny')
})

test('Settings set the limits on documents', async ({ page, app }) => {
  await page.goto(app + '#settings/documents')
  const card = page.locator('#documents')
  await card.getByLabel(/Characters one read gives/).fill('500')
  await card.getByLabel(/Characters one read gives/).press('Tab')
  await expect(card.getByLabel(/Characters one read gives/)).toHaveValue('1000')
  await card.getByLabel(/Searches and reads in one answer/).fill('5')
  await card.getByLabel(/Searches and reads in one answer/).press('Tab')
  await expect
    .poll(async () => (await (await storeRequest(app, '/settings')).json()).documentReads)
    .toBe(5)
  const settings = await (await storeRequest(app, '/settings')).json()
  expect(settings.documentsReadChars).toBe(1000)
})

test('changes not saved wait for the user, and what would replace them asks first', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await storeRequest(app, '/documents/j', 'PUT', JENNY)
  await storeRequest(app, '/documents/c', 'PUT', {
    ...JENNY,
    topic: 'Cibsalao',
    document: { look: 'armour' },
  })
  await page.goto(app + '#documents')
  const list = page.getByRole('region', { name: 'Documents' })
  const editor = page.getByRole('region', { name: 'Document editor' })
  await list.getByRole('button', { name: /^Jenny/ }).click()
  await expect(editor.getByLabel('Topic')).toHaveValue('Jenny')
  await editor.getByLabel('look', { exact: true }).fill('auburn hair')

  // another page and back: the change is there still
  await page.getByRole('button', { name: 'Chat', exact: true }).click()
  await page.getByRole('button', { name: 'Documents', exact: true }).click()
  await expect(editor.getByLabel('look', { exact: true })).toHaveValue('auburn hair')
  await expect(editor).toContainText('Not saved yet')

  // a new document, another one, a restore: each asks first
  const leave = page.getByRole('dialog', { name: 'Discard your changes?' })
  await page.getByRole('button', { name: 'New document' }).click()
  await expect(leave).toBeVisible()
  await leave.getByRole('button', { name: 'Keep editing' }).click()
  await list.getByRole('button', { name: /^Cibsalao/ }).click()
  await expect(leave).toBeVisible()
  await leave.getByRole('button', { name: 'Keep editing' }).click()
  await expect(editor.getByLabel('look', { exact: true })).toHaveValue('auburn hair')

  // saved elsewhere meanwhile: the save is refused, and Discard shows it as it is now
  await storeRequest(app, '/documents/j', 'PUT', {
    ...JENNY,
    document: { ...JENNY.document, look: 'grey hair' },
    base_version: 1,
  })
  await editor.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(editor.getByRole('alert')).toContainText('saved elsewhere')
  await editor.getByRole('button', { name: 'Discard changes' }).click()
  await expect(editor.getByLabel('look', { exact: true })).toHaveValue('grey hair')
  await expect(editor).not.toContainText('Not saved yet')

  // the same keys in another order are a version of their own
  await editor.getByRole('tab', { name: 'JSON' }).click()
  await editor
    .getByLabel(/^JSON/)
    .fill(
      JSON.stringify({ look: 'grey hair', aliases: ['Jen'], prompting: JENNY.document.prompting }),
    )
  await editor.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(editor).toContainText('Saved as version 3.')
  await editor.getByRole('tab', { name: /History/ }).click()
  await expect(editor.locator('li.history__version').first()).toContainText(
    'The order of its keys.',
  )

  // a reply's read opens the document it read, not the first in the list
  flm.documentCall = { document_type: 'character_bible', topic: 'Cibsalao' }
  await page.getByRole('button', { name: 'Chat', exact: true }).click()
  await send(page, 'What does Cibsalao wear?')
  const reply = lastReply(page)
  await expect(answerOf(reply)).toHaveText('Hello there!')
  await openWork(reply)
  await reply
    .locator('.wstep', { hasText: 'Reads' })
    .getByRole('button', { name: 'Cibsalao' })
    .click()
  await expect(editor.getByLabel('Topic')).toHaveValue('Cibsalao')
  await expect(editor.getByLabel('look', { exact: true })).toHaveValue('armour')
})

test('an export the server refuses says why', async ({ page, app }) => {
  const jenny = { document_type: 'character_bible', topic: 'Jenny', document: {}, files: [] }
  await storeRequest(app, '/documents/jenny', 'PUT', jenny)
  await page.goto(app + '#documents')
  const list = page.getByRole('region', { name: 'Documents' })
  const button = list.getByRole('button', { name: 'Export the character_bible documents' })
  await expect(button).toBeVisible()

  // deleted from another page meanwhile
  await storeRequest(app, '/documents/jenny', 'DELETE')
  await button.click()
  await expect(list.getByRole('status')).toHaveText(
    'Couldn’t export the character_bible documents. There are no documents of this type.',
  )
})
