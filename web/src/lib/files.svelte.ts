// The Files page's files (views/Files.svelte): read from the server a page at a time, newest
// first, searched and filtered there (store/files.rs); deleted from every chat they're in; and
// shown in a chat.
import { tick } from 'svelte'
import { reloadConversations, store, whenSaved } from './convs.svelte'
import { saveOriginal } from './export'
import { goToFile } from './files-rail.svelte'
import { chatsOf, displayName, hashesOf, sourceOf, totalSize } from './files-list'
import { RequestError } from './http'
import { route } from './router.svelte'
import type { FileChat, FileCounts, FileFilter, KeptFile } from './server-types'
import { deleteStoredFiles, getFilesPage } from './store-api'

/** The most files a page has, read to select them all (the server's FILES_PAGE_MOST). */
const MOST_AT_ONCE = 500

const NO_COUNTS: FileCounts = { all: 0, uploaded: 0, generated: 0, downloaded: 0 }

export const files = $state({
  /** what is shown: the search, and the filter */
  q: '',
  filter: 'all' as FileFilter,
  /** the files read so far, newest first */
  items: [] as KeptFile[],
  /** where the next page starts: none when every file is read */
  next: null as string | null,
  /** how many files the search finds under each filter */
  counts: { ...NO_COUNTS },
  /** the bytes of all the files it finds under the filter */
  size: 0,
  /** the first page is read */
  loaded: false,
  /** a page is being read */
  loading: false,
  /** the first page couldn't be read */
  error: '',
  /** a later page couldn't be read */
  moreError: '',
})

/** Bumped by each new search or filter: a page read for an earlier one is dropped. */
let asked = 0

/** Reads the first page of what `q` finds under `filter`. */
export async function loadFiles(filter: FileFilter = files.filter, q: string = files.q) {
  const ask = ++asked
  files.filter = filter
  files.q = q
  files.loading = true
  try {
    const page = await getFilesPage({ filter, q: q.trim() })
    if (ask !== asked) return
    files.items = page.files
    files.next = page.next
    files.counts = page.counts
    files.size = page.size
    files.error = ''
    files.moreError = ''
  } catch {
    if (ask !== asked) return
    files.error = 'Couldn’t load the files.'
  } finally {
    if (ask === asked) {
      files.loaded = true
      files.loading = false
    }
  }
}

/** Reads the next page, if there is one and none is being read: `limit` files at most. */
export async function loadMore(limit?: number) {
  if (!files.next || files.loading) return
  const ask = asked
  files.loading = true
  try {
    const page = await getFilesPage({
      filter: files.filter,
      q: files.q.trim(),
      after: files.next,
      limit,
    })
    if (ask !== asked) return
    // a file already read, should its place have moved since, isn't shown twice
    const read = new Set(files.items.map((file) => file.hash))
    files.items.push(...page.files.filter((file) => !read.has(file.hash)))
    files.next = page.next
    files.counts = page.counts
    files.size = page.size
    files.moreError = ''
  } catch {
    if (ask === asked) files.moreError = 'Couldn’t load more files.'
  } finally {
    if (ask === asked) files.loading = false
  }
}

const moment = () => new Promise((resolve) => setTimeout(resolve, 50))

/** Reads every page left, to select them all. Answers whether it did, before another search. */
export async function loadAll(): Promise<boolean> {
  const ask = asked
  const stillAsked = () => ask === asked
  while (files.next && !files.moreError && stillAsked()) {
    // a page being read as the list scrolled comes first
    if (files.loading) await moment()
    else await loadMore(MOST_AT_ONCE)
  }
  return stillAsked() && !files.next
}

/** Deletes files from every chat they're in. The chats' writes from this page go first, and the
 * open chat is read again after. Answers why not, when the server refuses. */
export async function deleteFiles(list: KeptFile[]): Promise<string | null> {
  const chats = chatsOf(list).map(({ chat }) => chat.id)
  await Promise.all(chats.map(whenSaved))
  try {
    await deleteStoredFiles(hashesOf(list))
  } catch (error) {
    return error instanceof RequestError ? error.message : 'Couldn’t delete the files.'
  }
  // they were shown, so the search found them under the filter: they leave its counts
  const gone = new Set(list.map((file) => file.hash))
  const deleted = files.items.filter((file) => gone.has(file.hash))
  files.items = files.items.filter((file) => !gone.has(file.hash))
  for (const file of deleted) {
    files.counts.all--
    files.counts[sourceOf(file)]--
  }
  files.size -= totalSize(deleted)
  await reloadConversations(chats).catch(() => {})
  return null
}

/** Saves a file as it was kept: a picture the user attached as its original. */
export function saveFile(file: KeptFile) {
  void saveOriginal({
    name: displayName(file),
    mime: file.mime,
    size: file.size,
    hash: file.also[0] ?? file.hash,
  })
}

const frame = () => new Promise((resolve) => requestAnimationFrame(resolve))

/** Opens a chat the file is in, at the file. */
export async function showInChat(chat: FileChat, hash: string) {
  location.hash = '#chat/' + encodeURIComponent(chat.id)
  // the address is followed, and the chat read, in a moment
  const until = Date.now() + 5000
  while (Date.now() < until) {
    if (route.view === 'chat' && store.cur?.id === chat.id && !store.loading) break
    await frame()
  }
  await tick()
  // after the chat has scrolled to its end, as it does when it opens
  await frame()
  await frame()
  await goToFile(chat.message, hash)
}
