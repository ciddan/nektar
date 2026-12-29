import { afterEach, beforeEach, expect, test, vi } from 'vitest'

const api = vi.hoisted(() => ({
  getDraft: vi.fn(),
  putDraft: vi.fn(),
  removeDraft: vi.fn(),
}))
vi.mock('./store-api', () => api)

const { composer, draftKey, forgetDraft, hasDraft, openDraft, saveDraftNow } =
  await import('./drafts.svelte')

const kept = (text: string) => ({ text, skill: null, images: [], docs: [] })
const pass = (ms = 0) => vi.advanceTimersByTimeAsync(ms)

beforeEach(() => {
  vi.useFakeTimers()
  vi.clearAllMocks()
  api.getDraft.mockResolvedValue(null)
  api.putDraft.mockResolvedValue(undefined)
  api.removeDraft.mockResolvedValue(undefined)
})

afterEach(async () => {
  openDraft('') // lets go of the draft the test left open
  await pass(1000)
  vi.useRealTimers()
})

test('a chat with no message yet has its draft under the new chat', () => {
  const conv = { id: 'c', messages: [], branches: [] } as unknown as Parameters<typeof draftKey>[0]
  expect(draftKey(null)).toBe('new')
  expect(draftKey(conv)).toBe('new')
  // one whose messages were all set aside has begun
  const begun = { id: 'c', messages: [], branches: [{}] } as unknown as typeof conv
  expect(draftKey(begun)).toBe('c')
})

test('a draft saves itself once the writing rests, and an empty one is deleted', async () => {
  openDraft('a')
  await pass()
  composer.draft.text = 'hel'
  await pass(300)
  composer.draft.text = 'hello'
  await pass(300)
  expect(api.putDraft).not.toHaveBeenCalled()
  await pass(300)
  expect(api.putDraft.mock.calls).toEqual([['a', kept('hello')]])
  expect(hasDraft({ id: 'a' })).toBe(true)

  composer.draft.text = ''
  saveDraftNow()
  await pass()
  expect(api.removeDraft.mock.calls).toEqual([['a']])
  expect(hasDraft({ id: 'a', draft: true })).toBe(false)
})

test('leaving a chat saves its draft at once, and coming back reads it after that', async () => {
  openDraft('b')
  await pass()
  composer.draft.text = 'half a thought'
  let saved = () => {}
  api.putDraft.mockReturnValue(new Promise<void>((resolve) => (saved = resolve)))
  openDraft('elsewhere')
  await pass()
  expect(api.putDraft).toHaveBeenCalledWith('b', kept('half a thought'))
  api.getDraft.mockClear()
  api.getDraft.mockResolvedValue(kept('half a thought'))
  openDraft('b')
  await pass()
  // the server may not have it yet
  expect(api.getDraft).not.toHaveBeenCalledWith('b')
  saved()
  await pass()
  expect(composer.draft.text).toBe('half a thought')
})

test('what the user has begun writing isn’t replaced by the server’s draft', async () => {
  let answer: (draft: unknown) => void = () => {}
  api.getDraft.mockReturnValue(new Promise((resolve) => (answer = resolve)))
  openDraft('d')
  await pass()
  composer.draft.text = 'new words'
  answer(kept('old words'))
  await pass()
  expect(composer.draft.text).toBe('new words')
})

test('a draft read from the server isn’t saved back to it', async () => {
  api.getDraft.mockResolvedValue(kept('from the phone'))
  openDraft('e')
  await pass(2000)
  expect(composer.draft.text).toBe('from the phone')
  expect(api.putDraft).not.toHaveBeenCalled()
})

test('a document still being read isn’t saved, and its draft is kept until it is', async () => {
  openDraft('f')
  await pass()
  const doc = { id: 1, name: 'a.pdf', text: '', pages: 0, images: [], note: '' }
  composer.draft.docs.push({ ...doc, state: 'reading' })
  openDraft('elsewhere')
  await pass(1000)
  expect(api.putDraft).not.toHaveBeenCalled()
  api.getDraft.mockClear()
  openDraft('f')
  expect(composer.draft.docs).toHaveLength(1)
  expect(api.getDraft).not.toHaveBeenCalled()
  // read: saved with the rest
  Object.assign(composer.draft.docs[0] as object, { state: 'ready', text: 'words' })
  await pass(1000)
  expect(api.putDraft.mock.lastCall?.[1].docs).toMatchObject([{ name: 'a.pdf', text: 'words' }])
})

test('the draft of a deleted chat isn’t saved any more', async () => {
  openDraft('g')
  await pass()
  composer.draft.text = 'too late'
  await pass(100)
  forgetDraft('g')
  await pass(1000)
  expect(api.putDraft).not.toHaveBeenCalled()
  expect(hasDraft({ id: 'g', draft: true })).toBe(false)
})
