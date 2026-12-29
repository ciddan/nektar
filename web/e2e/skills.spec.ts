// Skills: instructions for one kind of task each, kept in a library. The model sees their names
// and descriptions, and loads the one that fits with use_skill; or the user picks one for a
// message. A loaded skill goes with the conversation's later turns, and survives a summary.
import { readFile } from 'node:fs/promises'
import { answerOf, expectOnlyAnswer, lastReply, repliesIn } from './chat'
import { SUMMARY, type ChatBody, type ChatMessage } from './fake-flm'
import { expect, test } from './fixtures'
import {
  TEXT_MODEL,
  chooseModel,
  chooseModelAlone,
  openConversation,
  savedMessages,
  seedConversations,
  send,
  storeRequest,
} from './helpers'
import { repliesSaved, skillSaved, storedSettings } from './saved'

const IMAGE_SKILL = {
  name: 'Image prompts',
  description: 'when the user wants a prompt for an image generator',
  text: 'Describe the subject first, then the light, then the lens.',
  updated: 2,
}
const WRITING_SKILL = {
  name: 'Technical writing',
  description: 'for documentation and how-to guides',
  text: 'Write short sentences. Name every step.',
  updated: 1,
}

/** A question of about 6,700 tokens, by the page's guess: a fifth of the fake models' context. */
const question = (n: number) => `Question ${n}: ` + 'grow '.repeat(4000)

async function seedSkills(app: string) {
  await storeRequest(app, '/skills/image', 'PUT', IMAGE_SKILL)
  await storeRequest(app, '/skills/writing', 'PUT', WRITING_SKILL)
}

const text = (m: ChatMessage | undefined) => (typeof m?.content === 'string' ? m.content : '')
const skillTool = (body: ChatBody) => body.tools?.find((t) => t.function.name === 'use_skill')
/** the messages that load a skill: the call, and the instructions it answered with */
const loads = (body: ChatBody) =>
  body.messages.filter(
    (m) => m.tool_calls?.some((c) => c.function.name === 'use_skill') || m.role === 'tool',
  )

test('a skill is written in the library and offered to the model', async ({ page, app, flm }) => {
  await chooseModel(app, TEXT_MODEL)
  await page.goto(app + '#skills')
  await page.getByRole('button', { name: 'New skill' }).click()
  const editor = page.getByRole('region', { name: 'Skill editor' })
  await editor.getByLabel('Name').fill('Image prompts')
  // without instructions, the model can't use it
  await expect(editor).toContainText('needs a name and instructions')
  await editor.getByLabel('When to use it').fill(IMAGE_SKILL.description)
  await editor.getByLabel('Instructions').fill(IMAGE_SKILL.text)
  await expect(editor).not.toContainText('needs a name and instructions')
  await expect(page.getByRole('region', { name: 'Skills' })).toContainText(IMAGE_SKILL.description)

  // kept on the server, once the last edit has reached it: it is sent after a pause in the typing
  await skillSaved(app, 'Image prompts', {
    description: IMAGE_SKILL.description,
    text: IMAGE_SKILL.text,
  })
  await page.reload()
  await expect(
    page.getByRole('region', { name: 'Skill editor' }).getByLabel('Instructions'),
  ).toHaveValue(IMAGE_SKILL.text)

  await page.goto(app)
  await send(page, 'hello')
  await expect(answerOf(lastReply(page))).toHaveText('Hello there!')
  const request = flm.last
  expect(skillTool(request)?.function.parameters?.properties?.name?.enum).toEqual(['Image prompts'])
  // the model sees the name and when to use it, not the instructions
  const system = text(request.messages[0])
  expect(system).toContain('- Image prompts: when the user wants a prompt for an image generator')
  expect(JSON.stringify(request.messages)).not.toContain(IMAGE_SKILL.text)
  await expect(lastReply(page).locator('.used-skill')).toHaveCount(0)
})

test('the model loads the skill that fits, and later turns keep it', async ({ page, app, flm }) => {
  await chooseModel(app, TEXT_MODEL)
  await seedSkills(app)
  flm.skillCall = 'Image prompts'
  await page.goto(app)
  await send(page, 'a cat in the rain')
  await expectOnlyAnswer(lastReply(page), 'Hello there!')
  await expect(lastReply(page).locator('.used-skill')).toHaveText(
    /Uses the skill Image prompts\s*chosen by the model/,
  )

  // the call, then the request again with the instructions as its result
  expect(flm.requests).toHaveLength(2)
  const answer = flm.requests[1]!.messages.at(-1)!
  expect(answer.role).toBe('tool')
  expect(text(answer)).toContain(IMAGE_SKILL.text)

  // the next turn is sent the load again, before the reply that followed it
  flm.skillCall = null
  await send(page, 'now a dog')
  await expect(repliesIn(page)).toHaveCount(2)
  await expectOnlyAnswer(lastReply(page), 'Hello there!')
  const later = flm.last
  const [call, result] = loads(later)
  expect(call!.tool_calls![0]!.function.arguments).toBe('{"name":"Image prompts"}')
  expect(text(result)).toContain(IMAGE_SKILL.text)
  const roles = later.messages.map((m) => m.role)
  expect(roles.slice(1)).toEqual(['user', 'assistant', 'tool', 'assistant', 'user'])

  // asked to load it again, the model is told it has it
  flm.skillCall = 'Image prompts'
  await send(page, 'and a bird')
  await expect(repliesIn(page)).toHaveCount(3)
  await expectOnlyAnswer(lastReply(page), 'Hello there!')
  expect(text(flm.last.messages.at(-1))).toContain('already loaded')
  await expect(lastReply(page).locator('.used-skill')).toHaveCount(0)

  // saved with its reply
  await repliesSaved(app, 'a cat in the rain', 3)
  await page.reload()
  await openConversation(page, 'a cat in the rain')
  await expect(page.locator('.used-skill')).toHaveCount(1)
})

test('a skill picked for a message is loaded before the model answers', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  await seedSkills(app)
  await page.goto(app)
  await page.getByRole('button', { name: 'Options' }).click()
  await page.locator('.pop.open').getByRole('button', { name: 'Technical writing' }).click()
  const chip = page.locator('.hint .webchip', { hasText: 'Technical writing' })
  await expect(chip).toBeVisible()

  await send(page, 'How do I install it?')
  await expectOnlyAnswer(lastReply(page), 'Hello there!')
  await expect(lastReply(page).locator('.used-skill')).toHaveText(
    /Uses the skill Technical writing\s*chosen by you/,
  )
  // one request, with the load already in it, after the question
  expect(flm.requests).toHaveLength(1)
  const roles = flm.last.messages.map((m) => m.role)
  expect(roles.slice(-3)).toEqual(['user', 'assistant', 'tool'])
  expect(text(flm.last.messages.at(-1))).toContain(WRITING_SKILL.text)
  // for that message only
  await expect(chip).toHaveCount(0)
})

test('a skill loaded before a summary goes on in the system prompt', async ({ page, app, flm }) => {
  await chooseModel(app, TEXT_MODEL)
  await seedSkills(app)
  // four questions of about 6,700 tokens each, by the page's guess: the next turn summarizes
  const used = { name: IMAGE_SKILL.name, text: IMAGE_SKILL.text }
  await seedConversations(app, [
    {
      id: 'posters',
      title: 'Posters',
      created: 1,
      messages: [1, 2, 3, 4].flatMap((n) => [
        { role: 'user', content: question(n) },
        {
          role: 'assistant',
          content: `Answer ${n}`,
          finish: 'stop',
          ...(n === 1 ? { skills: [used] } : {}),
        },
      ]),
    },
  ])
  await page.goto(app)
  await openConversation(page, 'Posters')
  await send(page, 'One more?')
  await expect(answerOf(lastReply(page))).toHaveText('Hello there!')

  const [summary, turn] = flm.requests
  // the summary is asked for with the load where it happened
  expect(text(loads(summary!)[1])).toContain(IMAGE_SKILL.text)
  // and the turn, without that message, has it in the system prompt
  const system = text(turn!.messages[0])
  expect(system).toContain(SUMMARY)
  expect(system).toContain('These skills were loaded earlier in the conversation')
  expect(system).toContain(`## Image prompts\n\n${IMAGE_SKILL.text}`)
  expect(loads(turn!)).toHaveLength(0)
  const saved = (await savedMessages(app, 'Posters')) as { skills?: unknown }[]
  expect(saved[1]!.skills).toEqual([used])
})

test('without skills, the model is offered no tools', async ({ page, app, flm }) => {
  await chooseModelAlone(app, TEXT_MODEL)
  await page.goto(app)
  await send(page, 'hello')
  await expect(answerOf(lastReply(page))).toHaveText('Hello there!')
  expect(flm.last.tools).toBeUndefined()
  await page.getByRole('button', { name: 'Options' }).click()
  await expect(page.locator('.pop.open')).not.toContainText('Skill for this message')
})

test('a skill carries files, each with its description', async ({ page, app }) => {
  await seedSkills(app)
  await page.goto(app + '#skills')
  await page.getByRole('button', { name: /^Image prompts when/ }).click()
  const files = page.getByRole('region', { name: 'Files' })
  const picker = files.locator('input[type=file][multiple]')
  const workflow =
    '{"6": {"class_type": "CLIPTextEncode", "_meta": {"title": "@prompt"}, "inputs": {"text": "a cat"}}}'
  await picker.setInputFiles([
    { name: 'portrait.json', mimeType: 'application/json', buffer: Buffer.from(workflow) },
    { name: 'negatives.txt', mimeType: 'text/plain', buffer: Buffer.from('blurry, extra fingers') },
  ])
  const description = files.getByLabel('What portrait.json is')
  await expect(description).toBeVisible()
  await expect(files.getByLabel('What negatives.txt is')).toBeVisible()
  await expect(files).toContainText('21 B')
  // what Nektar recognized: a workflow and its slot; nothing in a text file
  await expect(files.locator('.skill-file__recognized')).toHaveText([
    /^ComfyUI workflow: prompt \(text\) \(ComfyUI's address isn't set in Settings/,
  ])
  // more than a line: what each slot means
  await description.fill('The portrait workflow.\n`prompt`: comma-separated tags, subject first.')

  // two files of one name at once are refused, and it says why
  await picker.setInputFiles([
    { name: 'styles.txt', mimeType: 'text/plain', buffer: Buffer.from('ink') },
    { name: 'Styles.TXT', mimeType: 'text/plain', buffer: Buffer.from('oil') },
  ])
  await expect(files.getByRole('alert')).toContainText('Styles.TXT is there twice')
  await expect(files.getByLabel(/^What .* is$/)).toHaveCount(2)

  // kept on the server, in order, with the description
  const workflowIs = 'The portrait workflow.\n`prompt`: comma-separated tags, subject first.'
  await skillSaved(app, 'image', {
    files: [{ name: 'portrait.json', description: workflowIs }, { name: 'negatives.txt' }],
  })
  await page.reload()
  await page.getByRole('button', { name: /^Image prompts when/ }).click()
  await expect(files.getByLabel(/^What .* is$/)).toHaveCount(2)
  await expect(files.locator('.skill-file__name')).toHaveText(['portrait.json', 'negatives.txt'])
  await expect(description).toHaveValue(
    'The portrait workflow.\n`prompt`: comma-separated tags, subject first.',
  )

  // saved again as it was
  const download = page.waitForEvent('download')
  await files.getByRole('button', { name: 'Save portrait.json' }).click()
  const saved = await download
  expect(saved.suggestedFilename()).toBe('portrait.json')
  expect((await readFile(await saved.path())).toString()).toBe(workflow)

  // a file named as one the skill has is its new version: the name and description stay
  const savedAs = async () => {
    const saving = page.waitForEvent('download')
    await files.getByRole('button', { name: 'Save portrait.json' }).click()
    return (await readFile(await (await saving).path())).toString()
  }
  const dogs = workflow.replace('a cat', 'a dog')
  await picker.setInputFiles({
    name: 'Portrait.JSON',
    mimeType: 'application/json',
    buffer: Buffer.from(dogs),
  })
  await expect.poll(savedAs).toBe(dogs)
  await expect(files.locator('.skill-file__name')).toHaveText(['portrait.json', 'negatives.txt'])
  await expect(description).toHaveValue(
    'The portrait workflow.\n`prompt`: comma-separated tags, subject first.',
  )
  // and a file's Replace takes its new version whatever that is called
  const foxes = workflow.replace('a cat', 'a red fox')
  const chooser = page.waitForEvent('filechooser')
  await files.getByRole('button', { name: 'Replace portrait.json' }).click()
  await (
    await chooser
  ).setFiles({
    name: 'portrait (v3).json',
    mimeType: 'application/json',
    buffer: Buffer.from(foxes),
  })
  await expect(files.locator('.skill-file__head').first()).toContainText('103 B')
  await expect(files.locator('.skill-file__name')).toHaveText(['portrait.json', 'negatives.txt'])
  await expect(description).toHaveValue(
    'The portrait workflow.\n`prompt`: comma-separated tags, subject first.',
  )
  expect(await savedAs()).toBe(foxes)

  // a copy of the skill carries them too
  await page.getByRole('button', { name: 'Duplicate Image prompts' }).click()
  await expect(files.locator('.skill-file__name')).toHaveText(['portrait.json', 'negatives.txt'])
  await page.getByRole('button', { name: /^Image prompts when/ }).click()

  // removing asks first
  await files.getByRole('button', { name: 'Remove negatives.txt' }).click()
  await files.getByRole('button', { name: 'Keep' }).click()
  await expect(files.getByLabel('What negatives.txt is')).toBeVisible()
  await files.getByRole('button', { name: 'Remove negatives.txt' }).click()
  await files.getByRole('button', { name: 'Remove', exact: true }).click()
  await expect(files.getByLabel('What negatives.txt is')).toHaveCount(0)
  await expect
    .poll(async () => {
      const skills = (await (await storeRequest(app, '/skills')).json()) as {
        id: string
        files: { name: string }[]
      }[]
      return skills.find((s) => s.id === 'image')?.files.map((f) => f.name)
    })
    .toEqual(['portrait.json'])
})

/** A zip file's entries by path, read through its directory. The server stores them as they
 * are, not compressed. */
function unzip(zip: Buffer): Map<string, Buffer> {
  const end = zip.length - 22
  expect(zip.readUInt32LE(end)).toBe(0x06054b50)
  const entries = new Map<string, Buffer>()
  let at = zip.readUInt32LE(end + 16)
  for (let i = 0; i < zip.readUInt16LE(end + 10); i++) {
    const size = zip.readUInt32LE(at + 24)
    const nameLength = zip.readUInt16LE(at + 28)
    const name = zip.toString('utf8', at + 46, at + 46 + nameLength)
    const local = zip.readUInt32LE(at + 42)
    const data = local + 30 + zip.readUInt16LE(local + 26) + zip.readUInt16LE(local + 28)
    entries.set(name, zip.subarray(data, data + size))
    at += 46 + nameLength + zip.readUInt16LE(at + 30) + zip.readUInt16LE(at + 32)
  }
  return entries
}

test('a skill exports as a zip file with its files', async ({ page, app }) => {
  const upload = await fetch(app + '/store/files', {
    method: 'POST',
    headers: { 'X-Nektar-UI': '1', 'Content-Type': 'text/plain' },
    body: 'blurry, extra fingers',
  })
  const { hash } = (await upload.json()) as { hash: string }
  const file = { name: 'negatives.txt', hash, mime: 'text/plain', description: 'What to keep out.' }
  await storeRequest(app, '/skills/image', 'PUT', { ...IMAGE_SKILL, files: [file] })
  await page.goto(app + '#skills')
  await page.getByRole('button', { name: /^Image prompts when/ }).click()

  // an edit still being saved goes into the export
  await page.getByLabel(/^Instructions/).fill('Subject, light, lens.')
  const download = page.waitForEvent('download')
  await page.getByRole('button', { name: 'Export Image prompts' }).click()
  const saved = await download
  expect(saved.suggestedFilename()).toBe('image-prompts-skill.zip')
  expect(saved.url()).toBe(`${app}/store/skills/image/export`)
  const entries = unzip(await readFile(await saved.path()))
  expect([...entries.keys()]).toEqual(['skill.json', 'files/negatives.txt'])
  expect(JSON.parse(entries.get('skill.json')!.toString())).toEqual({
    format: 'nektar-skill',
    version: 1,
    skill: {
      id: 'image',
      name: IMAGE_SKILL.name,
      description: IMAGE_SKILL.description,
      instructions: 'Subject, light, lens.',
      updated: expect.any(Number),
    },
    files: [
      {
        name: 'negatives.txt',
        path: 'files/negatives.txt',
        description: 'What to keep out.',
        mime: 'text/plain',
        size: 21,
        sha256: hash,
      },
    ],
  })
  expect(entries.get('files/negatives.txt')!.toString()).toBe('blurry, extra fingers')

  // an export that fails says why
  await page.route('**/store/skills/image/export', (route) =>
    route.fulfill({
      status: 500,
      json: { error: 'The data store could not complete the request.' },
    }),
  )
  await page.getByRole('button', { name: 'Export Image prompts' }).click()
  await expect(page.getByRole('alert')).toHaveText(
    'Couldn’t export Image prompts. The data store could not complete the request.',
  )
})

test('an exported skill imports as a new one, with its files', async ({ page, app }) => {
  const upload = await fetch(app + '/store/files', {
    method: 'POST',
    headers: { 'X-Nektar-UI': '1', 'Content-Type': 'text/plain' },
    body: 'blurry, extra fingers',
  })
  const { hash } = (await upload.json()) as { hash: string }
  const file = { name: 'negatives.txt', hash, mime: 'text/plain', description: 'What to keep out.' }
  await storeRequest(app, '/skills/image', 'PUT', { ...IMAGE_SKILL, files: [file] })
  const zip = Buffer.from(await (await storeRequest(app, '/skills/image/export')).arrayBuffer())
  await storeRequest(app, '/skills/image', 'DELETE')

  const importing = async (name: string, buffer: Buffer) => {
    const chooser = page.waitForEvent('filechooser')
    await page.getByRole('button', { name: 'Import a skill' }).click()
    await (await chooser).setFiles({ name, mimeType: 'application/zip', buffer })
  }
  // from the empty library; a file that isn't an export says why
  await page.goto(app + '#skills')
  await importing('notes.zip', Buffer.from('not a zip'))
  await expect(page.getByRole('alert')).toHaveText(
    "Couldn’t import notes.zip. The file isn't a zip file.",
  )
  await importing('image-prompts-skill.zip', zip)
  const name = page.getByRole('textbox', { name: 'Name', exact: true })
  await expect(name).toHaveValue('Image prompts')
  await expect(page.getByLabel(/^Instructions/)).toHaveValue(IMAGE_SKILL.text)
  const files = page.getByRole('region', { name: 'Files' })
  await expect(files.getByLabel('What negatives.txt is')).toHaveValue('What to keep out.')
  await expect(page.getByRole('alert')).toHaveCount(0)

  // again, beside it: a name another skill has gets "(imported)"
  await importing('image-prompts-skill.zip', zip)
  await expect(name).toHaveValue('Image prompts (imported)')
  await expect(page.getByRole('button', { name: /^Image prompts/ })).toHaveCount(2)
  const saving = page.waitForEvent('download')
  await files.getByRole('button', { name: 'Save negatives.txt' }).click()
  expect((await readFile(await (await saving).path())).toString()).toBe('blurry, extra fingers')
  await page.reload()
  await expect(page.getByRole('button', { name: /^Image prompts \(imported\)/ })).toBeVisible()
})

test('the model reads a file its skill carries, and the reply shows it', async ({
  page,
  app,
  flm,
}) => {
  await chooseModel(app, TEXT_MODEL)
  const upload = await fetch(app + '/store/files', {
    method: 'POST',
    headers: { 'X-Nektar-UI': '1', 'Content-Type': 'text/plain' },
    body: 'blurry, extra fingers',
  })
  const { hash } = (await upload.json()) as { hash: string }
  await storeRequest(app, '/skills/image', 'PUT', {
    ...IMAGE_SKILL,
    files: [{ name: 'negatives.txt', hash, mime: 'text/plain', description: 'What to keep out.' }],
  })
  flm.skillCall = 'Image prompts'
  flm.readCall = { skill: 'Image prompts', file: 'negatives.txt' }
  await page.goto(app)
  await send(page, 'a portrait please')
  await expectOnlyAnswer(lastReply(page), 'Hello there!')
  await expect(lastReply(page).locator('.wstep').filter({ hasText: 'Reads' })).toContainText(
    'Reads negatives.txt from Image prompts',
  )
  await expect(lastReply(page)).toContainText('21 characters')

  // the model was told of the file with the skill, then given its text
  const answers = flm.last.messages.filter((m) => m.role === 'tool').map(text)
  expect(answers[0]).toContain('- negatives.txt (text/plain, 21 bytes):\n  What to keep out.')
  expect(answers[1]).toContain('blurry, extra fingers')
})

test("a skill that comes with Nektar is read-only, turned off in the library, and duplicated as one's own", async ({
  page,
  appWithBuiltinSkills: app,
  flm,
}) => {
  await chooseModelAlone(app, TEXT_MODEL)
  await page.goto(app + '#skills')
  const list = page.getByRole('region', { name: 'Skills' })
  const row = list.locator('.library-row', { hasText: 'Skill authoring' })
  await expect(row.locator('.badge')).toHaveText('Built-in')
  await expect(row.getByRole('button', { name: 'Delete Skill authoring' })).toHaveCount(0)
  await row.getByRole('button', { name: /^Skill authoring/ }).click()
  const editor = page.getByRole('region', { name: 'Skill editor' })
  await expect(editor.getByLabel('Name')).toHaveAttribute('readonly')
  await expect(editor.getByLabel('Instructions')).toHaveAttribute('readonly')
  const files = editor.getByRole('region', { name: 'Files' })
  await expect(files.locator('.skill-file__name')).toHaveText([
    'reference.md',
    'package_skill.py',
    'comfyui.md',
  ])
  await expect(files.getByRole('button', { name: 'Add file' })).toBeHidden()
  await expect(files.getByRole('button', { name: /^Remove / })).toHaveCount(0)

  // offered to the model while it's on
  await page.goto(app)
  await send(page, 'hello')
  await expect(answerOf(lastReply(page))).toHaveText('Hello there!')
  expect(skillTool(flm.last)?.function.parameters?.properties?.name?.enum).toEqual([
    'Skill authoring',
  ])

  // off: kept, but not offered, and so after a reload
  await page.goto(app + '#skills')
  await page.getByRole('switch', { name: 'Use this skill' }).click()
  await expect(row.locator('.badge')).toHaveText('Off')
  await expect.poll(async () => (await storedSettings(app)).skillsOff).toHaveLength(1)
  await page.reload()
  await expect(page.getByRole('switch', { name: 'Use this skill' })).toHaveAttribute(
    'aria-checked',
    'false',
  )
  await page.goto(app)
  await send(page, 'hello again')
  await expect(answerOf(lastReply(page))).toHaveText('Hello there!')
  expect(flm.last.tools).toBeUndefined()

  // a duplicate is the user's own: editable, with the files, and deletable
  await page.goto(app + '#skills')
  await row.getByRole('button', { name: 'Duplicate Skill authoring' }).click()
  await expect(editor.getByLabel('Name')).toHaveValue('Skill authoring (copy)')
  await expect(editor.getByLabel('Name')).not.toHaveAttribute('readonly')
  await editor.getByLabel('Name').fill('My skill authoring')
  // left at once, with the copy still being saved and its name waiting: the name is saved too,
  // though this page may have asked for the skills just before it was
  await page.reload()
  const names = async () => {
    const saved = await fetch(app + '/store/skills', { headers: { 'X-Nektar-UI': '1' } })
    return ((await saved.json()) as { name: string }[]).map((s) => s.name)
  }
  await expect.poll(names).toContain('My skill authoring')
  await page.reload()
  const copy = list.locator('.library-row', { hasText: 'My skill authoring' })
  await expect(copy.getByRole('button', { name: 'Delete My skill authoring' })).toBeVisible()
  await copy.getByRole('button', { name: /^My skill authoring/ }).click()
  await expect(
    page.getByRole('region', { name: 'Files' }).locator('.skill-file__name'),
  ).toHaveCount(3)
})
