<script lang="ts">
  // Every file in the chats: what the user attached, and what Nektar made, newest first, under
  // the day it came, as a list or a gallery (FilesGallery.svelte). A picture opens large; another file is saved; its chat opens at it. Files
  // are deleted from every chat they're in, one at a time or selected together: with Select, a
  // Ctrl- or Shift-click, or on a touch screen a long press.
  import { SvelteSet } from 'svelte/reactivity'
  import { fileTag } from '../lib/chat-files'
  import {
    byDay,
    chatsOf,
    displayName,
    filterCounts,
    ORIGIN_ICONS,
    originLabel,
    shownFiles,
    totalSize,
    type FileFilter,
  } from '../lib/files-list'
  import { deleteFiles, files, loadFiles, saveFile, showInChat } from '../lib/files.svelte'
  import FilesGallery from '../lib/FilesGallery.svelte'
  import Icon from '../lib/Icon.svelte'
  import Lightbox, { type PictureDetail } from '../lib/Lightbox.svelte'
  import { longPress } from '../lib/long-press'
  import PoseCanvas from '../lib/mascot/PoseCanvas.svelte'
  import { TILE_SIZES } from '../lib/masonry'
  import type { KeptFile } from '../lib/server-types'
  import { settings } from '../lib/settings.svelte'
  import { storedPreview } from '../lib/stored-image'
  import { byteSize, host, webUrl } from '../lib/util'

  void loadFiles()

  let query = $state('')
  let filter = $state<FileFilter>('all')
  const counts = $derived(filterCounts(files.items, query))
  const shown = $derived(shownFiles(files.items, filter, query))
  const days = $derived(byDay(shown))

  const FILTERS: { value: FileFilter; label: string }[] = [
    { value: 'all', label: 'All' },
    { value: 'uploaded', label: 'Uploaded' },
    { value: 'generated', label: 'Generated' },
    { value: 'downloaded', label: 'Downloaded' },
  ]

  // ---- selecting several

  let selecting = $state(false)
  const selected = new SvelteSet<string>()
  const chosen = $derived(shown.filter((file) => selected.has(file.hash)))
  /** the file a Shift-click selects from */
  let anchor: string | null = null

  function stopSelecting() {
    selecting = false
    selected.clear()
    anchor = null
  }

  function toggle(file: KeptFile, range = false) {
    selecting = true
    const from = anchor ? shown.findIndex((f) => f.hash === anchor) : -1
    const to = shown.indexOf(file)
    if (range && from >= 0) {
      for (const f of shown.slice(Math.min(from, to), Math.max(from, to) + 1)) selected.add(f.hash)
    } else if (selected.has(file.hash)) {
      selected.delete(file.hash)
    } else {
      selected.add(file.hash)
    }
    anchor = file.hash
  }

  // ---- opening

  const pictures = $derived(shown.filter((file) => file.picture))
  let enlarged = $state<number | null>(null)
  const details = $derived(
    pictures.map(
      (file): PictureDetail => ({
        caption: `${displayName(file)} · ${originLabel(file)} · ${file.chats[0]?.title ?? ''}`,
        go: () => {
          enlarged = null
          if (file.chats[0]) void showInChat(file.chats[0], file.hash)
        },
        save: () => saveFile(file),
      }),
    ),
  )

  function open(file: KeptFile, event: MouseEvent) {
    if (selecting || event.ctrlKey || event.metaKey || event.shiftKey) {
      toggle(file, event.shiftKey)
      return
    }
    if (file.picture) enlarged = pictures.indexOf(file)
    else saveFile(file)
  }

  const time = (created: number) =>
    new Date(created).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })

  // ---- deleting

  let doomed = $state<KeptFile[]>([])
  let deleting = $state(false)
  let refusal = $state('')
  let deleteDialog: HTMLDialogElement

  function askDelete(list: KeptFile[]) {
    if (!list.length) return
    doomed = list
    refusal = ''
    deleteDialog.showModal()
  }

  async function confirmDelete() {
    deleting = true
    refusal = (await deleteFiles(doomed)) ?? ''
    deleting = false
    if (refusal) return
    for (const file of doomed) selected.delete(file.hash)
    if (!selected.size) stopSelecting()
    deleteDialog.close()
  }

  /** "A", "A and B", "A, B and C" */
  const list = (names: string[]) =>
    names.length > 1 ? `${names.slice(0, -1).join(', ')} and ${names.at(-1)}` : (names[0] ?? '')

  const doomedChats = $derived(chatsOf(doomed))
  const plural = (n: number, one: string, many = one + 's') => `${n} ${n === 1 ? one : many}`
</script>

<div class="page__body">
  <div class="wrap files-page">
    <div class="files-tools">
      <label class="navsearch files-search">
        <Icon name="search" size="sm" />
        <input type="search" aria-label="Search files and chats" placeholder="Search files and chats" bind:value={query} />
      </label>
      <div class="seg files-filters" role="group" aria-label="Show">
        {#each FILTERS as f (f.value)}
          <button aria-pressed={filter === f.value} onclick={() => (filter = f.value)}>
            {f.label}<span class="files-count">{counts[f.value]}</span>
          </button>
        {/each}
      </div>
      <div class="seg files-view" role="group" aria-label="View">
        <button aria-pressed={settings.filesView === 'list'} title="List" aria-label="List" onclick={() => (settings.filesView = 'list')}
          ><Icon name="list" size="sm" /></button
        >
        <button
          aria-pressed={settings.filesView === 'gallery'}
          title="Gallery"
          aria-label="Gallery"
          onclick={() => (settings.filesView = 'gallery')}><Icon name="gridm" size="sm" /></button
        >
      </div>
      {#if settings.filesView === 'gallery'}
        <div class="seg files-view" role="group" aria-label="Tile size">
          {#each TILE_SIZES as size (size)}
            <button
              aria-pressed={settings.filesTile === size}
              title="{size[0]!.toUpperCase()}{size.slice(1)} tiles"
              aria-label="{size[0]!.toUpperCase()}{size.slice(1)} tiles"
              onclick={() => (settings.filesTile = size)}>{size[0]!.toUpperCase()}</button
            >
          {/each}
        </div>
      {/if}
      <span class="spacer"></span>
      {#if shown.length}
        <span class="files-total">{plural(shown.length, 'file')} · {byteSize(totalSize(shown))}</span>
      {/if}
      <button
        class="sbtn files-select"
        aria-pressed={selecting}
        disabled={!shown.length && !selecting}
        onclick={() => (selecting ? stopSelecting() : (selecting = true))}>{selecting ? 'Done' : 'Select'}</button
      >
    </div>

    {#if files.error}
      <section class="card notice" role="alert">
        {files.error}
        <button class="sbtn" onclick={() => void loadFiles()}>Retry</button>
      </section>
    {:else if !files.loaded}
      <p class="sub">Loading the files…</p>
    {:else if !shown.length}
      <section class="card files-empty">
        <PoseCanvas pose="read" scale={4} />
        {#if !files.items.length}
          <h1 class="h2">No files yet</h1>
          <p class="sub">Pictures and files you attach to a message, and what Nektar makes, show up here, from every chat.</p>
        {:else if query.trim() && !counts.all}
          <h1 class="h2">No files match “{query.trim()}”</h1>
          <p class="sub">The search looks in the files’ names and their chats’ titles.</p>
        {:else if filter === 'uploaded'}
          <h1 class="h2">Nothing uploaded yet</h1>
          <p class="sub">
            Pictures and files you attach to a message show up here, from every chat. The {plural(counts.generated, 'file')}
            Nektar made {counts.generated === 1 ? 'is' : 'are'} under Generated.
          </p>
          <button class="sbtn" onclick={() => (filter = 'generated')}>Show generated files</button>
        {:else if filter === 'downloaded'}
          <h1 class="h2">Nothing downloaded yet</h1>
          <p class="sub">Files a reply downloads from the web for its code show up here, from every chat.</p>
          <button class="sbtn" onclick={() => (filter = 'all')}>Show all files</button>
        {:else}
          <h1 class="h2">Nothing generated yet</h1>
          <p class="sub">Files a reply’s code writes, and pictures ComfyUI makes, show up here, from every chat.</p>
          <button class="sbtn" onclick={() => (filter = 'uploaded')}>Show uploaded files</button>
        {/if}
      </section>
    {:else if settings.filesView === 'gallery'}
      <section class="card files-gallery" aria-label="Files">
        <FilesGallery
          {days}
          {selecting}
          {selected}
          onopen={open}
          ontoggle={toggle}
          ondelete={(file) => askDelete([file])}
        />
      </section>
    {:else}
      <section class="card files-list" aria-label="Files" class:selecting>
        {#each days as day (day.label)}
          <h2 class="files-day">{day.label}</h2>
          <ul>
            {#each day.files as file (file.hash)}
              {@const name = displayName(file)}
              {@const isSelected = selected.has(file.hash)}
              {@const chat = file.chats[0]}
              <li class="file-row" class:selected={isSelected} use:longPress={() => toggle(file)}>
                {#if selecting}
                  <input
                    type="checkbox"
                    class="file-row__check"
                    aria-label="Select {name}"
                    checked={isSelected}
                    onclick={(e) => {
                      toggle(file, e.shiftKey)
                      // a Shift-click on a ticked box leaves it ticked, in the range
                      e.currentTarget.checked = selected.has(file.hash)
                    }}
                  />
                {/if}
                <!-- the thumbnail does what the name does: one stop for the keyboard -->
                <button class="file-row__thumb" tabindex="-1" aria-hidden="true" onclick={(e) => open(file, e)}>
                  {#if file.picture}
                    <img use:storedPreview={file.hash} alt="" />
                  {:else}
                    <span class="file-row__tag">{fileTag({ ...file, name })}</span>
                  {/if}
                </button>
                <span class="file-row__text">
                  <button
                    class="file-row__name"
                    title={selecting ? `Select ${name}` : file.picture ? `Show ${name} larger` : `Save ${name}`}
                    onclick={(e) => open(file, e)}>{name}</button
                  >
                  <span class="file-row__where">
                    {#if chat}
                      <button class="file-row__chat" title="Show it in {chat.title}" onclick={() => void showInChat(chat, file.hash)}
                        >{chat.title}</button
                      >
                    {/if}
                    {#if file.chats.length > 1}<span>· +{plural(file.chats.length - 1, 'more chat')}</span>{/if}
                    {#if file.background}<span>· in the background</span>{/if}
                    {#if file.url}
                      <span
                        >· from <a class="file-row__from" href={webUrl(file.url)} target="_blank" rel="noopener noreferrer" title={file.url}
                          >{host(file.url) || file.url}</a
                        ></span
                      >
                    {/if}
                  </span>
                </span>
                <span class="file-row__origin is-{file.origin}" title={file.url ? `Downloaded from ${file.url}` : originLabel(file)}
                  ><Icon name={ORIGIN_ICONS[file.origin]} size="xs" /><span class="file-row__origin-text">{originLabel(file)}</span></span
                >
                <span class="file-row__size">{byteSize(file.size)}</span>
                <span class="file-row__time">{time(file.created)}</span>
                <button
                  class="btn-icon file-row__delete"
                  aria-label="Delete {name}"
                  title="Delete"
                  onclick={() => askDelete([file])}><Icon name="trash" size="sm" /></button
                >
              </li>
            {/each}
          </ul>
        {/each}
      </section>
    {/if}

    {#if selecting && chosen.length}
      {@const chats = chatsOf(chosen).length}
      <div class="files-bar" role="region" aria-label="Selected files">
        <b>{chosen.length} selected</b>
        <span class="files-bar__about">{byteSize(totalSize(chosen))}, in {plural(chats, 'chat')}</span>
        <button class="sbtn" onclick={() => shown.forEach((file) => selected.add(file.hash))}>Select all {shown.length}</button>
        <button class="sbtn" onclick={() => selected.clear()}>Clear</button>
        <button class="sbtn files-bar__delete" onclick={() => askDelete(chosen)}
          ><Icon name="trash" size="sm" />Delete {plural(chosen.length, 'file')}</button
        >
      </div>
    {/if}
  </div>
</div>

{#if enlarged !== null && pictures.length}
  <Lightbox images={pictures.map((file) => file.hash)} bind:index={enlarged} {details} onclose={() => (enlarged = null)} />
{/if}

<dialog class="card library-delete files-delete" aria-labelledby="files-delete-title" bind:this={deleteDialog}>
  {#if doomed.length}
    {@const one = doomed.length === 1}
    {@const names = doomedChats.map(({ chat, count }) =>
      one || doomedChats.length === 1 ? chat.title : `${chat.title} (${plural(count, 'file')})`,
    )}
    <h2 class="h2" id="files-delete-title">
      Delete {one ? displayName(doomed[0]!) : `${doomed.length} files`}?
    </h2>
    <div class="files-delete__thumbs">
      {#each doomed.slice(0, 8) as file (file.hash)}
        {#if file.picture}
          <img use:storedPreview={file.hash} alt="" />
        {:else}
          <span class="file-row__tag">{fileTag({ ...file, name: displayName(file) })}</span>
        {/if}
      {/each}
      {#if doomed.length > 8}<span class="file-row__tag">+{doomed.length - 8}</span>{/if}
    </div>
    <p class="sub">
      {one ? 'It’s' : 'They’re'} in {doomedChats.length === 1 ? names[0] : `${doomedChats.length} chats: ${list(names)}`}.
      {doomedChats.length === 1 ? 'It' : 'Each'} will show that {one ? 'a file was' : 'files were'} deleted where
      {one ? 'it was' : 'they were'}. {one ? 'Its preview goes' : 'Their previews go'} too.
    </p>
    <p class="sub">This can’t be undone. {byteSize(totalSize(doomed))} is freed.</p>
    {#if refusal}<p class="sub files-delete__refusal" role="alert">{refusal}</p>{/if}
    <div class="row">
      <form method="dialog"><button class="sbtn">Cancel</button></form>
      <button class="sbtn files-bar__delete" disabled={deleting} onclick={confirmDelete}
        ><Icon name="trash" size="sm" />Delete {one ? 'file' : `${doomed.length} files`}</button
      >
    </div>
  {/if}
</dialog>

<style>
  .files-page {
    max-width: 980px;
    /* the rows fit the page's width, not the window's: the chats' list may be open beside it */
    container-type: inline-size;
  }
  .files-tools {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }
  /* narrower before the tools wrap: the four filters and Select fit beside it */
  .files-search {
    flex: 1 1 180px;
    max-width: 300px;
    min-width: 180px;
    margin: 0;
  }
  .files-count {
    margin-left: 7px;
    color: var(--ink-muted);
    font-weight: 500;
    font-variant-numeric: tabular-nums;
  }
  .files-total {
    color: var(--ink-muted);
    font-size: 13px;
    font-variant-numeric: tabular-nums;
  }
  /* the view's buttons: an icon or a letter each */
  .files-view button {
    min-width: 34px;
    padding: 0 9px;
  }
  .files-gallery {
    padding: 12px;
  }
  .files-select[aria-pressed='true'] {
    border-color: var(--accent);
    color: var(--accent-text);
  }
  .files-list {
    padding: 8px 10px 14px;
  }
  .files-list ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .files-day {
    margin: 12px 10px 6px;
    font-size: 12px;
    font-weight: 600;
    color: var(--ink-muted);
  }
  .file-row {
    display: grid;
    grid-template-columns: 40px minmax(0, 1fr) auto 72px 72px 32px;
    align-items: center;
    column-gap: 14px;
    padding: 6px 8px;
    border-radius: 12px;
  }
  .selecting .file-row {
    grid-template-columns: 18px 40px minmax(0, 1fr) auto 72px 72px 32px;
  }
  .file-row:hover,
  .file-row:focus-within {
    background: var(--surface-2);
  }
  .file-row.selected {
    background: var(--accent-tint);
  }
  .file-row__check {
    width: 18px;
    height: 18px;
    margin: 0;
    accent-color: var(--accent);
  }
  .file-row__thumb {
    width: 40px;
    height: 40px;
    padding: 0;
    border: 0;
    border-radius: 9px;
    overflow: hidden;
    background: var(--surface-2);
    cursor: pointer;
  }
  .file-row__thumb img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  .file-row__tag {
    display: inline-grid;
    place-items: center;
    width: 40px;
    height: 40px;
    box-sizing: border-box;
    border: 1px solid var(--line);
    border-radius: 9px;
    background: var(--surface-2);
    color: var(--ink);
    font-size: 10.5px;
    font-weight: 900;
    letter-spacing: 0.04em;
  }
  .file-row__text {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 1px;
    min-width: 0;
  }
  .file-row__name,
  .file-row__chat {
    max-width: 100%;
    padding: 0;
    border: 0;
    background: none;
    font: inherit;
    text-align: left;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    cursor: pointer;
  }
  .file-row__name {
    color: var(--ink);
    font-size: 13.5px;
    font-weight: 600;
  }
  .file-row__where {
    display: flex;
    gap: 5px;
    max-width: 100%;
    font-size: 12px;
    color: var(--ink-muted);
    white-space: nowrap;
  }
  .file-row__chat {
    min-width: 0;
    color: var(--accent-text);
  }
  .file-row__name:hover,
  .file-row__chat:hover,
  .file-row__from:hover {
    text-decoration: underline;
  }
  .file-row__from {
    color: inherit;
    text-decoration: none;
  }
  .file-row__origin {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 3px 9px;
    border-radius: 999px;
    background: var(--surface-2);
    color: var(--ink-soft);
    font-size: 11.5px;
    font-weight: 600;
  }
  .file-row__origin.is-comfyui {
    color: var(--accent-text);
  }
  .file-row__size,
  .file-row__time {
    white-space: nowrap;
    color: var(--ink-muted);
    font-size: 12.5px;
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  .file-row__delete {
    width: 30px;
    height: 30px;
    opacity: 0;
  }
  .file-row:hover .file-row__delete,
  .file-row:focus-within .file-row__delete {
    opacity: 1;
  }
  .file-row__delete:hover {
    color: var(--del);
  }
  @media (hover: none) {
    .file-row__delete {
      opacity: 1;
    }
    /* a long press selects: no text selection or picture menu under the finger */
    .file-row {
      -webkit-touch-callout: none;
      user-select: none;
    }
  }
  .files-empty {
    display: grid;
    justify-items: center;
    gap: 10px;
    padding: 48px 24px;
    text-align: center;
  }
  .files-empty p {
    max-width: 52ch;
    margin: 0 0 4px;
  }
  /* what is selected, and deleting it: over the list's foot */
  .files-bar {
    position: sticky;
    bottom: 16px;
    align-self: center;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 8px 8px 16px;
    border: 1px solid var(--line);
    border-radius: 14px;
    background: var(--surface);
    box-shadow: 0 8px 30px rgb(0 0 0 / 35%);
    font-size: 13px;
  }
  .files-bar__about {
    color: var(--ink-muted);
  }
  .files-bar__delete {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--del);
  }
  .files-delete__thumbs {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin: 12px 0 4px;
  }
  .files-delete__thumbs img {
    width: 40px;
    height: 40px;
    border-radius: 9px;
    object-fit: cover;
  }
  .files-delete .sub {
    margin-top: 10px;
  }
  .files-delete .row {
    margin-top: 16px;
  }
  .files-delete__refusal {
    color: var(--del);
  }
  /* a narrow page: the size and time go, the kind stays */
  @container (max-width: 640px) {
    .file-row__size,
    .file-row__time {
      display: none;
    }
    .file-row {
      grid-template-columns: 40px minmax(0, 1fr) auto 32px;
      column-gap: 10px;
    }
    .selecting .file-row {
      grid-template-columns: 18px 40px minmax(0, 1fr) auto 32px;
    }
    .files-bar {
      flex-wrap: wrap;
      justify-content: center;
    }
  }
  /* a phone: the four filters two by two, the kind as its icon, the chat's name alone */
  @container (max-width: 460px) {
    .files-filters {
      display: grid;
      grid-template-columns: 1fr 1fr;
      width: 100%;
    }
    .file-row__origin {
      padding: 6px;
    }
    .file-row__origin-text,
    .file-row__where > span {
      display: none;
    }
  }
</style>
