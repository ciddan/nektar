<script lang="ts">
  // The Files page as a gallery: each day's files as tiles in columns, pictures in their own
  // shape (masonry.ts), other files as cards with their type. A tile opens, selects and is
  // deleted as a row of the list does (views/Files.svelte); over it, under the pointer, its name
  // and chat, and buttons to go to it and to delete it.
  import type { SvelteSet } from 'svelte/reactivity'
  import { fileTag } from './chat-files'
  import { displayName, originLabel } from './files-list'
  import { showInChat } from './files.svelte'
  import Icon from './Icon.svelte'
  import { longPress } from './long-press'
  import { TILE_WIDTH, columnCount, heightFor, intoColumns } from './masonry'
  import type { KeptFile } from './server-types'
  import { settings } from './settings.svelte'
  import { storedPreview } from './stored-image'
  import { byteSize } from './util'

  let {
    days,
    selecting,
    selected,
    onopen,
    ontoggle,
    ondelete,
  }: {
    days: { label: string; files: KeptFile[] }[]
    selecting: boolean
    selected: SvelteSet<string>
    onopen: (file: KeptFile, event: MouseEvent) => void
    ontoggle: (file: KeptFile, range: boolean) => void
    ondelete: (file: KeptFile) => void
  } = $props()

  const GAP = 8
  const ICONS = { uploaded: 'upload', code: 'term', comfyui: 'spark2' }

  let width = $state(0)
  const columns = $derived(columnCount(width, TILE_WIDTH[settings.filesTile], GAP))
  const laidOut = $derived(
    days.map((day) => ({
      label: day.label,
      columns: intoColumns(day.files.map(heightFor), columns).map((places) =>
        places.map((at) => day.files[at]!),
      ),
    })),
  )
</script>

<div class="gallery" bind:clientWidth={width} style:--gap="{GAP}px">
  {#each laidOut as day (day.label)}
    <h2 class="gallery__day">{day.label}</h2>
    <div class="gallery__columns">
      {#each day.columns as column, c (c)}
        <ul class="gallery__column">
          {#each column as file (file.hash)}
            {@const name = displayName(file)}
            {@const isSelected = selected.has(file.hash)}
            {@const chat = file.chats[0]}
            <li
              class="tile"
              class:selected={isSelected}
              class:card={!file.picture}
              style:aspect-ratio="1 / {heightFor(file)}"
              use:longPress={() => ontoggle(file, false)}
            >
              <button
                class="tile__open"
                title={selecting ? `Select ${name}` : file.picture ? `Show ${name} larger` : `Save ${name}`}
                aria-label={name}
                onclick={(e) => onopen(file, e)}
              >
                {#if file.picture}
                  <img use:storedPreview={file.hash} alt="" />
                {:else}
                  <b class="tile__tag">{fileTag({ ...file, name })}</b>
                  <span class="tile__card-name">{name}</span>
                  <small>{byteSize(file.size)}</small>
                {/if}
              </button>
              {#if selecting}
                <input
                  type="checkbox"
                  class="tile__check"
                  aria-label="Select {name}"
                  checked={isSelected}
                  onclick={(e) => {
                    ontoggle(file, e.shiftKey)
                    e.currentTarget.checked = selected.has(file.hash)
                  }}
                />
              {/if}
              <div class="tile__about">
                <span class="tile__name"><Icon name={ICONS[file.origin]} size="xs" />{name}</span>
                {#if chat}<span class="tile__chat">{chat.title}{file.chats.length > 1 ? ` +${file.chats.length - 1}` : ''}</span>{/if}
              </div>
              <div class="tile__actions">
                {#if chat}
                  <button
                    class="tile__btn"
                    title="Show it in {chat.title}"
                    aria-label="Show {name} in {chat.title}"
                    onclick={() => void showInChat(chat, file.hash)}><Icon name="cont" size="xs" /></button
                  >
                {/if}
                <button class="tile__btn tile__delete" title="Delete" aria-label="Delete {name}" onclick={() => ondelete(file)}
                  ><Icon name="trash" size="xs" /></button
                >
              </div>
              <span class="sr-only">{originLabel(file)}</span>
            </li>
          {/each}
        </ul>
      {/each}
    </div>
  {/each}
</div>

<style>
  .gallery__day {
    margin: 14px 2px 8px;
    font-size: 12px;
    font-weight: 600;
    color: var(--ink-muted);
  }
  .gallery__day:first-child {
    margin-top: 2px;
  }
  .gallery__columns {
    display: flex;
    gap: var(--gap);
    align-items: flex-start;
  }
  .gallery__column {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: var(--gap);
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .tile {
    position: relative;
    border-radius: 12px;
    overflow: hidden;
    background: var(--surface-2);
    outline: 2px solid transparent;
    outline-offset: 2px;
  }
  .tile.selected {
    outline-color: var(--accent);
  }
  .tile__open {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 6px;
    width: 100%;
    height: 100%;
    padding: 10px;
    border: 0;
    background: none;
    color: var(--ink);
    font: inherit;
    cursor: zoom-in;
  }
  .tile:not(.card) .tile__open {
    padding: 0;
  }
  .card .tile__open {
    border: 1px solid var(--line);
    border-radius: 12px;
    cursor: pointer;
  }
  .tile__open img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  .tile__tag {
    font-size: 15px;
    font-weight: 900;
    letter-spacing: 0.04em;
  }
  .tile__card-name {
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 12px;
  }
  .tile__open small {
    color: var(--ink-muted);
    font-size: 11px;
  }
  .tile__check {
    position: absolute;
    top: 8px;
    left: 8px;
    width: 20px;
    height: 20px;
    margin: 0;
    accent-color: var(--accent);
  }
  /* its name and chat along the foot, and its buttons in the corner: under the pointer or the
     focus. A touch screen has none: a long press selects, and the picture shown large goes to
     its message */
  .tile__about {
    position: absolute;
    inset: auto 0 0;
    display: flex;
    flex-direction: column;
    gap: 1px;
    padding: 22px 9px 7px;
    background: linear-gradient(transparent, rgb(10 12 16 / 82%));
    color: #fff;
    font-size: 11.5px;
    pointer-events: none;
    opacity: 0;
    transition: opacity var(--dur);
  }
  .card .tile__about {
    display: none;
  }
  .tile__name,
  .tile__chat {
    display: flex;
    align-items: center;
    gap: 5px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .tile__name {
    font-weight: 600;
  }
  .tile__chat {
    display: block;
    color: rgb(255 255 255 / 75%);
  }
  .tile__actions {
    position: absolute;
    top: 6px;
    right: 6px;
    display: flex;
    gap: 4px;
    opacity: 0;
    transition: opacity var(--dur);
  }
  .tile:hover :is(.tile__about, .tile__actions),
  .tile:focus-within :is(.tile__about, .tile__actions) {
    opacity: 1;
  }
  .tile__btn {
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    padding: 0;
    border: 0;
    border-radius: 8px;
    background: rgb(17 19 24 / 78%);
    color: #fff;
    cursor: pointer;
  }
  .tile__delete:hover {
    color: var(--del);
  }
  @media (hover: none) {
    .tile__actions {
      display: none;
    }
    /* a long press selects: no text selection or picture menu under the finger */
    .tile {
      -webkit-touch-callout: none;
      user-select: none;
    }
  }
  .sr-only {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
  }
</style>
