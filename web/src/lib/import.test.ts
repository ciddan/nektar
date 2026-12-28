// importJson with the store and the kept prompts stood in for: a picture "uploaded" answers a
// name made from its type and size, and prompts are a plain list.
import { beforeEach, describe, expect, test, vi } from 'vitest'
import stored from '../../../crates/nektar-server/src/turns/steps/stored.json?raw'
import type { Prompt } from './prompts.svelte'

const kept = vi.hoisted(() => ({ items: [] as Prompt[], uploads: [] as Blob[] }))

vi.mock('./prompts.svelte', () => ({
  prompts: kept,
  addPrompt(name: string, text: string) {
    const id = `new-${kept.items.length}`
    kept.items.unshift({
      id,
      name: name.trim() || 'Imported prompt',
      text,
      updated: 0,
      suggest: false,
      suggestPrompt: '',
    })
    return id
  },
}))

vi.mock('./store-api', () => ({
  async uploadPicture(picture: Blob) {
    kept.uploads.push(picture)
    return `${picture.type}:${picture.size}`
  },
}))

const { importJson, ImportError } = await import('./import')

const exported = (body: unknown, name = 'Garden plans.json') =>
  new File([typeof body === 'string' ? body : JSON.stringify(body)], name)

/** A one-pixel-sized stand-in: three bytes, as a data URL. */
const PICTURE = 'data:image/png;base64,' + btoa('abc')

beforeEach(() => {
  kept.items = []
  kept.uploads = []
})

describe('an exported conversation read back', () => {
  test('is a new conversation, its messages each following the one before', async () => {
    const conv = await importJson(
      exported({
        title: '  Garden plans  ',
        messages: [
          { role: 'user', content: 'What grows in shade?' },
          { role: 'assistant', content: 'Ferns.', reasoning: 'Shade, so ferns.' },
          { role: 'user', content: 'And in sun?' },
        ],
      }),
    )
    expect(conv.title).toBe('Garden plans')
    expect(conv.promptId).toBeNull()
    expect(conv.branches).toEqual([])
    expect(conv.messages.map((m) => [m.role, m.content, m.reasoning])).toEqual([
      ['user', 'What grows in shade?', undefined],
      ['assistant', 'Ferns.', 'Shade, so ferns.'],
      ['user', 'And in sun?', undefined],
    ])
    const [first, second, third] = conv.messages
    expect(first!.parent).toBeNull()
    expect(second!.parent).toBe(first!.id)
    expect(third!.parent).toBe(second!.id)
    // each its own id, and in order by time
    expect(new Set(conv.messages.map((m) => m.id)).size).toBe(3)
    expect(second!.created).toBeGreaterThan(first!.created)
    expect(third!.created).toBeGreaterThan(second!.created)
  })

  test('is named after its file when it has no title', async () => {
    const messages = [{ role: 'user', content: 'Hi' }]
    expect((await importJson(exported({ messages }, 'Notes.JSON'))).title).toBe('Notes')
    expect((await importJson(exported({ title: ' ', messages }, '.json'))).title).toBe(
      'Imported chat',
    )
  })

  test('has its pictures put in the store, and is named them', async () => {
    const conv = await importJson(
      exported({
        messages: [
          { role: 'user', content: 'Look', images: [PICTURE, PICTURE] },
          { role: 'assistant', content: 'I see.' },
        ],
      }),
    )
    expect(conv.messages[0]!.images).toEqual(['image/png:3', 'image/png:3'])
    expect(conv.messages[1]!.images).toBeUndefined()
    expect(kept.uploads).toHaveLength(2)
    expect(new TextDecoder().decode(await kept.uploads[0]!.arrayBuffer())).toBe('abc')
  })

  test('keeps a document’s text, or says that the file had none', async () => {
    const conv = await importJson(
      exported({
        messages: [
          {
            role: 'user',
            content: 'Read these',
            documents: [
              'old.pdf',
              { name: 'new.pdf', text: 'Its text', pages: 2 },
              { name: 'bare.txt', pages: 0 },
              { text: 'no name' },
              7,
            ],
          },
        ],
      }),
    )
    const none = '(The document’s text was not in the exported file.)'
    expect(conv.messages[0]!.docs).toEqual([
      { name: 'old.pdf', text: none },
      { name: 'new.pdf', text: 'Its text', pages: 2 },
      { name: 'bare.txt', text: none },
    ])
  })

  test('keeps a reply’s steps, sources and skills that are whole, and no one else’s', async () => {
    const steps = [
      { kind: 'run', language: 'python', code: 'print(1)', state: 'ok' },
      { kind: 'search', q: 'ferns', url: '', state: 'ok', results: [1] },
      { kind: 'read', skill: 's', file: 'a.md', state: 'ok' },
      { kind: 'image', skill: 's', file: 'w.json', slots: {}, state: 'ok' },
      { kind: 'view', path: '/work/out/crop.png', state: 'ok', size: [640, 480] },
      { kind: 'unread', tool: 'run', chars: 310, cut_off: true, state: 'err' },
      // not whole, or of no kind there is
      { kind: 'run', state: 'ok' },
      { kind: 'view', state: 'ok' },
      { kind: 'open', q: '', url: 'https://example.com' },
      { kind: 'read', skill: 's' },
      { kind: 'unread', tool: 'run' },
      { kind: 'launch', code: 'x' },
      'a step',
      null,
    ]
    const sources = [{ url: 'https://example.com', title: 'Example' }, { title: 'No address' }]
    const skills = [{ name: 'Gardening', text: 'Dig.' }, { name: 'No text' }]
    const conv = await importJson(
      exported({
        messages: [
          { role: 'user', content: 'Q', steps, sources, skills },
          { role: 'assistant', content: 'A', steps, sources, skills },
          { role: 'assistant', content: 'B', steps: 'none', sources: {}, skills: null },
        ],
      }),
    )
    const [question, reply, bare] = conv.messages
    expect(question).not.toHaveProperty('steps')
    expect(question).not.toHaveProperty('sources')
    expect(question).not.toHaveProperty('skills')
    expect(reply!.steps).toEqual(steps.slice(0, 6))
    expect(reply!.sources).toEqual(sources.slice(0, 1))
    expect(reply!.skills).toEqual(skills.slice(0, 1))
    expect(bare).not.toHaveProperty('steps')
  })

  test('takes the kept prompt with the same text, or makes one', async () => {
    kept.items = [
      {
        id: 'p1',
        name: 'Short',
        text: 'Be brief.\n',
        updated: 1,
        suggest: false,
        suggestPrompt: '',
      },
    ]
    const messages = [{ role: 'user', content: 'Hi' }]
    const same = await importJson(
      exported({ messages, systemPrompt: { name: 'Other name', text: '  Be brief.' } }),
    )
    expect(same.promptId).toBe('p1')
    expect(kept.items).toHaveLength(1)

    const made = await importJson(
      exported({ messages, systemPrompt: { name: 'Pirate', text: 'Talk like one.' } }),
    )
    expect(kept.items[0]).toMatchObject({
      id: made.promptId,
      name: 'Pirate',
      text: 'Talk like one.',
    })

    const unnamed = await importJson(exported({ messages, systemPrompt: { text: 'Rhyme.' } }))
    expect(kept.items[0]).toMatchObject({ id: unnamed.promptId, name: 'Imported prompt' })

    // no prompt, or an empty one, is none
    for (const systemPrompt of [undefined, null, 'Be brief.', {}, { text: '  ' }, { text: 7 }]) {
      expect((await importJson(exported({ messages, systemPrompt }))).promptId).toBeNull()
    }
    expect(kept.items).toHaveLength(3)
  })

  test('keeps the chat’s reasoning level, when it’s one', async () => {
    const messages = [{ role: 'user', content: 'Hi' }]
    expect((await importJson(exported({ messages, reasoning: 'xhigh' }))).reasoning).toBe('xhigh')
    for (const reasoning of [undefined, 'ultra', true]) {
      expect((await importJson(exported({ messages, reasoning }))).reasoning).toBeNull()
    }
  })
})

/** Why a file with `body` was refused. */
async function refused(body: unknown) {
  const failure = await importJson(exported(body)).catch((error: unknown) => error)
  expect(failure).toBeInstanceOf(ImportError)
  return (failure as Error).message
}

describe('a file that is no exported conversation is refused, saying why', () => {
  test('when it isn’t JSON', async () => {
    expect(await refused('{"messages": [')).toBe('The file isn’t JSON.')
    expect(await refused('')).toBe('The file isn’t JSON.')
  })

  test.each([[[1, 2]], ['"text"'], ['7'], ['null']])('when it is %j', async (body) => {
    expect(await refused(body)).toBe('The file isn’t an exported conversation.')
  })

  test.each([[{}], [{ messages: [] }], [{ messages: 'none' }], [{ messages: {} }]])(
    'when it has no messages: %j',
    async (body) => {
      expect(await refused(body)).toBe('The file has no messages to import.')
    },
  )

  test.each([
    [{ role: 'system', content: 'You are a pirate.' }],
    [{ role: 'user' }],
    [{ role: 'user', content: 7 }],
    [{ content: 'No role' }],
    ['a message'],
    [null],
  ])('when a message is %j', async (message) => {
    const messages = [{ role: 'user', content: 'Hi' }, message]
    expect(await refused({ messages })).toBe('The file has a message Nektar can’t read.')
  })

  test.each([['https://example.com/a.png'], ['data:image/png,abc'], [7], [null]])(
    'when a picture is %j, with none of them stored',
    async (picture) => {
      const messages = [{ role: 'user', content: 'Look', images: [picture] }]
      expect(await refused({ messages })).toBe('A picture in the file isn’t one Nektar can read.')
      expect(kept.uploads).toHaveLength(0)
    },
  )
})

describe('the steps of a reply read back', () => {
  /** The steps of a reply with `steps`, imported. */
  const stepsOf = async (steps: unknown[]) => {
    const reply = { role: 'assistant', content: 'Done.', steps }
    const conv = await importJson(exported({ messages: [reply] }))
    return conv.messages[0]!.steps
  }

  test('are those of every kind the server has written, as they were', async () => {
    // the server's own test of what it has stored, a step of each kind at least
    const { steps } = JSON.parse(stored) as { steps: { kind: string }[] }
    expect(new Set(steps.map((s) => s.kind)).size).toBe(17)
    expect(await stepsOf(steps)).toEqual(steps)
  })

  test('leave out one of no kind the page knows, or without what the page draws of it', async () => {
    const run = { kind: 'run', language: 'python', code: '1', state: 'ok' }
    const odd = [{ kind: 'dream' }, { kind: 'toString' }, { kind: 3 }, { kind: 'run' }, {}, 'run']
    expect(await stepsOf([...odd, run])).toEqual([run])
  })
})
