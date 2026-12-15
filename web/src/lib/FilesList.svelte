<script lang="ts">
  // The Files page as a list: a row for each file under the day it came. Every row is as tall,
  // so each one's place is known (files-layout.ts), and only the rows on screen are drawn: the
  // list stays light however many files are read. Near its end, `onnearend` reads more. A row
  // opens, selects and is deleted as views/Files.svelte has it.
  import type { SvelteSet } from 'svelte/reactivity'
  import { fileTag } from './chat-files'
  import { type Day, listLayout, onScreen, within } from './files-layout'
  import { displayName, ORIGIN_ICONS, originLabel } from './files-list'
  import { showInChat } from './files.svelte'
  import Icon from './Icon.svelte'
  import { longPress } from './long-press'
  import type { KeptFile } from './server-types'
  import { storedThumbnail } from './stored-image'
  import { byteSize, host, webUrl } from './util'

  let {
    days,
    selecting,
    selected,
    onopen,
    ontoggle,
    ondelete,
    onnearend,
  }: {
    days: Day[]
    selecting: boolean
    selected: SvelteSet<string>
    onopen: (file: KeptFile, event: MouseEvent) => void
    ontoggle: (file: KeptFile, range: boolean) => void
    ondelete: (file: KeptFile) => void
    onnearend: () => void
  } = $props()

  let view = $state({ from: 0, to: 0 })
  const layout = $derived(listLayout(days))
  const drawn = $derived(within(layout, view.from, view.to))

  // the list's end within a screen of the window's: the next page
  $effect(() => {
    if (view.to >= layout.height) onnearend()
  })

  const time = (created: number) =>
    new Date(created).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })

  const plural = (n: number, one: string, many = one + 's') => `${n} ${n === 1 ? one : many}`
</script>

<ul class="rows" class:selecting style:height="{layout.height}px" use:onScreen={(from, to) => (view = { from, to })}>
  {#each drawn as place (place.key)}
    {#if place.kind === 'day'}
      <li class="files-day" style:top="{place.top}px" style:height="{place.height}px"><h2>{place.label}</h2></li>
    {:else}
      {@const file = place.file}
      {@const name = displayName(file)}
      {@const isSelected = selected.has(file.hash)}
      {@const chat = file.chats[0]}
      <li
        class="file-row"
        class:selected={isSelected}
        style:top="{place.top}px"
        style:height="{place.height}px"
        use:longPress={() => ontoggle(file, false)}
      >
        {#if selecting}
          <input
            type="checkbox"
            class="file-row__check"
            aria-label="Select {name}"
            checked={isSelected}
            onclick={(e) => {
              ontoggle(file, e.shiftKey)
              // a Shift-click on a ticked box leaves it ticked, in the range
              e.currentTarget.checked = selected.has(file.hash)
            }}
          />
        {/if}
        <!-- the thumbnail does what the name does: one stop for the keyboard -->
        <button class="file-row__thumb" tabindex="-1" aria-hidden="true" onclick={(e) => onopen(file, e)}>
          {#if file.picture}
            <img use:storedThumbnail={file.hash} alt="" />
          {:else}
            <span class="file-row__tag">{fileTag({ ...file, name })}</span>
          {/if}
        </button>
        <span class="file-row__text">
          <button
            class="file-row__name"
            title={selecting ? `Select ${name}` : file.picture ? `Show ${name} larger` : `Save ${name}`}
            onclick={(e) => onopen(file, e)}>{name}</button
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
        <button class="btn-icon file-row__delete" aria-label="Delete {name}" title="Delete" onclick={() => ondelete(file)}
          ><Icon name="trash" size="sm" /></button
        >
      </li>
    {/if}
  {/each}
</ul>

<style>
  /* each row and heading where the layout puts it */
  .rows {
    position: relative;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .rows > li {
    position: absolute;
    left: 0;
    right: 0;
    box-sizing: border-box;
  }
  .files-day {
    display: flex;
    align-items: flex-end;
    padding: 0 10px 6px;
  }
  .files-day h2 {
    margin: 0;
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
  }
  /* a phone: the kind as its icon, the chat's name alone */
  @container (max-width: 460px) {
    .file-row__origin {
      padding: 6px;
    }
    .file-row__origin-text,
    .file-row__where > span {
      display: none;
    }
  }
</style>
