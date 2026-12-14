import { describe, expect, test } from 'vitest'
import { chatFiles, fileName, fileTag, groupLabel, ordered } from './chat-files'
import type { Msg, StoredFile } from './convs.svelte'

let made = 0
const msg = (fields: Partial<Msg>): Msg => ({
  id: `m${made}`,
  parent: null,
  created: ++made,
  role: 'assistant',
  content: '',
  ...fields,
})
const file = (name: string, mime: string, hash = name): StoredFile => ({
  name,
  mime,
  size: 1,
  hash,
})

describe('chatFiles', () => {
  test('a question: its pictures, and its files that are not pictures', () => {
    const question = msg({
      role: 'user',
      images: ['scaled'],
      files: [file('photo.jpg', 'image/jpeg', 'original'), file('log.csv', 'text/csv')],
    })
    expect(chatFiles([question])).toEqual([
      {
        message: question,
        files: [
          { hash: 'scaled', picture: true, origin: 'you' },
          { hash: 'log.csv', picture: false, origin: 'you', file: question.files![1] },
        ],
      },
    ])
  })

  test('an AVIF picture shows once, by its scaled copy, as any other picture does', () => {
    const question = msg({
      role: 'user',
      images: ['scaled'],
      files: [file('heron.avif', 'image/avif', 'original')],
    })
    expect(chatFiles([question])[0]!.files).toEqual([
      { hash: 'scaled', picture: true, origin: 'you' },
    ])
  })

  test("a reply: its code's files, and the pictures ComfyUI made in it", () => {
    const reply = msg({
      files: [
        file('chart.png', 'image/png'),
        file('data.csv', 'text/csv'),
        file('poster.png', 'image/png'),
      ],
      steps: [
        {
          kind: 'image',
          skill: 's',
          file: 'w.json',
          slots: {},
          state: 'ok',
          pictures: ['poster.png'],
        },
      ],
    })
    expect(chatFiles([reply])[0]!.files.map((f) => [f.hash, f.picture, f.origin])).toEqual([
      ['chart.png', true, 'code'],
      ['data.csv', false, 'code'],
      ['poster.png', true, 'comfyui'],
    ])
  })

  test('a picture made in the background shows once, with the note that said it was done', () => {
    const dusk = file('dusk.png', 'image/png')
    const step = {
      kind: 'image' as const,
      skill: 's',
      file: 'w.json',
      slots: {},
      state: 'ok' as const,
    }
    const reply = msg({
      files: [dusk],
      steps: [{ ...step, background: true, pictures: ['dusk.png'] }],
    })
    const note = msg({
      role: 'user',
      event: 'picture',
      images: ['dusk.png'],
      about: reply.id,
      step: 0,
      state: 'ok',
    })
    expect(chatFiles([reply, note])).toEqual([
      {
        message: note,
        files: [{ hash: 'dusk.png', picture: true, origin: 'background', file: dusk }],
      },
    ])
  })

  test('without its note yet, a picture made in the background shows with its reply', () => {
    const reply = msg({
      files: [file('dusk.png', 'image/png')],
      steps: [
        {
          kind: 'image',
          skill: 's',
          file: 'w.json',
          slots: {},
          state: 'ok',
          background: true,
          pictures: ['dusk.png'],
        },
      ],
    })
    expect(chatFiles([reply])[0]!.files[0]!.origin).toBe('background')
  })

  test('the same file again shows only where it was first', () => {
    const first = msg({ role: 'user', images: ['same'] })
    const again = msg({ role: 'user', images: ['same', 'other'] })
    expect(chatFiles([first, again]).map((g) => g.files.map((f) => f.hash))).toEqual([
      ['same'],
      ['other'],
    ])
  })

  test('a message without files makes no group', () => {
    expect(chatFiles([msg({ role: 'user', content: 'hi' }), msg({ content: 'hello' })])).toEqual([])
  })
})

describe('ordered', () => {
  const groups = chatFiles([
    msg({ role: 'user', images: ['a', 'b'] }),
    msg({ files: [file('c.png', 'image/png')] }),
  ])

  test('oldest first is as the chat has them', () => {
    expect(ordered(groups, 'oldest')).toBe(groups)
  })

  test('newest first turns the groups and their files around', () => {
    expect(ordered(groups, 'newest').map((g) => g.files.map((f) => f.hash))).toEqual([
      ['c.png'],
      ['b', 'a'],
    ])
    expect(groups[0]!.files.map((f) => f.hash)).toEqual(['a', 'b'])
  })
})

const label = (m: Msg) => groupLabel(chatFiles([m])[0]!)

describe('groupLabel', () => {
  const comfy = {
    kind: 'image' as const,
    skill: 's',
    file: 'w.json',
    slots: {},
    state: 'ok' as const,
  }
  test.each([
    ['You', msg({ role: 'user', images: ['a'] })],
    ['Code', msg({ files: [file('a.png', 'image/png')] })],
    [
      'ComfyUI',
      msg({ files: [file('a.png', 'image/png')], steps: [{ ...comfy, pictures: ['a.png'] }] }),
    ],
    [
      'ComfyUI and code',
      msg({
        files: [file('a.png', 'image/png'), file('b.csv', 'text/csv')],
        steps: [{ ...comfy, pictures: ['a.png'] }],
      }),
    ],
    ['Made in the background', msg({ role: 'user', event: 'picture', images: ['a'] })],
    [
      'Downloaded',
      msg({ files: [{ ...file('m.png', 'image/png'), url: 'https://example.com/m.png' }] }),
    ],
    [
      'Code and downloads',
      msg({
        files: [
          file('a.csv', 'text/csv'),
          { ...file('m.png', 'image/png'), url: 'https://e.com/m' },
        ],
      }),
    ],
    [
      'ComfyUI, code and downloads',
      msg({
        files: [
          file('a.png', 'image/png'),
          file('b.csv', 'text/csv'),
          { ...file('m.png', 'image/png'), url: 'https://e.com/m' },
        ],
        steps: [{ ...comfy, pictures: ['a.png'] }],
      }),
    ],
  ])('%s', (expected, m) => {
    expect(label(m)).toBe(expected)
  })
})

describe('fileTag', () => {
  test.each([
    [file('palette.csv', 'text/csv'), 'CSV'],
    [file('notes.PDF', 'application/pdf'), 'PDF'],
    [file('README', 'text/plain'), 'FILE'],
    [file('data', 'application/json'), 'JSON'],
    [file('archive.tar.gz', 'application/gzip'), 'GZ'],
  ])('%o is %s', (f, tag) => {
    expect(fileTag(f)).toBe(tag)
  })
})

describe('fileName', () => {
  test('a stored file by its name, a picture the user attached as theirs', () => {
    expect(
      fileName({ hash: 'h', picture: false, origin: 'code', file: file('a.csv', 'text/csv') }),
    ).toBe('a.csv')
    expect(fileName({ hash: 'h', picture: true, origin: 'you' })).toBe('Your picture')
    expect(fileName({ hash: 'h', picture: true, origin: 'background' })).toBe('Picture')
  })
})
