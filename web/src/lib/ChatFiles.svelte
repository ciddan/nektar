<script lang="ts">
  // The open chat's files, by the message they're in, newest or oldest first: pictures as
  // thumbnails, other files as tiles with their type. A picture opens large, with the chat's
  // other pictures; another file is saved. Each tile can go to its message, and the groups whose
  // messages are on screen say so. In the rail (FilesRail.svelte) and a phone's sheet
  // (FilesSheet.svelte).
  import { SvelteSet } from 'svelte/reactivity'
  import { fileName, fileTag, groupLabel, ordered, type ChatFile, type FileGroup } from './chat-files'
  import { saveOriginal } from './export'
  import { goToFile, openChatFiles } from './files-rail.svelte'
  import { threadWindow } from './thread-window.svelte'
  import Icon from './Icon.svelte'
  import Lightbox, { type PictureDetail } from './Lightbox.svelte'
  import { settings } from './settings.svelte'
  import { storedPreview } from './stored-image'

  let { onleave }: { /** called before going to a message: a sheet closes */ onleave?: () => void } =
    $props()

  const groups = $derived(ordered(openChatFiles(), settings.filesOrder))

  /** the pictures, in the order shown, for the lightbox to go through */
  const pictures = $derived(
    groups.flatMap((group) => group.files.filter((f) => f.picture).map((file) => ({ file, group }))),
  )
  /** the picture shown large, by its place among them */
  let enlarged = $state<number | null>(null)

  function groupIcon(group: FileGroup) {
    const label = groupLabel(group)
    if (label === 'You') return 'upload'
    if (label === 'Made in the background') return 'timer'
    const origins = group.files.map((file) => file.origin)
    if (origins.some((origin) => origin === 'comfyui' || origin === 'background')) return 'spark2'
    return origins.includes('code') ? 'term' : 'download'
  }

  /** when a message was saved: the time of day, and the day too when it isn't today */
  function when(created: number) {
    const at = new Date(created)
    const time = at.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })
    if (at.toDateString() === new Date().toDateString()) return time
    return `${at.toLocaleDateString([], { day: 'numeric', month: 'short' })}, ${time}`
  }

  function goTo(group: FileGroup, file: ChatFile) {
    enlarged = null
    onleave?.()
    goToFile(group.message.id, file.hash)
  }

  const details = $derived(
    pictures.map(
      ({ file, group }): PictureDetail => ({
        caption: `${fileName(file)} · ${groupLabel(group)} · ${when(group.message.created)}`,
        go: () => goTo(group, file),
        save: file.file && (() => saveOriginal(file.file!)),
      }),
    ),
  )

  function enlarge(file: ChatFile) {
    enlarged = pictures.findIndex((p) => p.file === file)
  }

  // the groups whose messages are in the chat's view, as it scrolls
  const onScreen = new SvelteSet<string>()
  const shownIds = $derived(groups.map((group) => group.message.id).join(' '))
  $effect(() => {
    const ids = shownIds.split(' ').filter(Boolean)
    // the thread draws only some of its messages: those it draws are watched as it draws them
    void threadWindow.start
    void threadWindow.end
    const observer = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          const id = entry.target.id.slice('msg-'.length)
          if (entry.isIntersecting) onScreen.add(id)
          else onScreen.delete(id)
        }
      },
      { root: document.querySelector('.stage') },
    )
    for (const id of ids) {
      const message = document.getElementById(`msg-${id}`)
      if (message) observer.observe(message)
    }
    return () => {
      observer.disconnect()
      onScreen.clear()
    }
  })
</script>

<div class="chat-files">
  <div class="seg chat-files__order" role="group" aria-label="Order">
    <button aria-pressed={settings.filesOrder === 'newest'} onclick={() => (settings.filesOrder = 'newest')}
      >Newest first</button
    >
    <button aria-pressed={settings.filesOrder === 'oldest'} onclick={() => (settings.filesOrder = 'oldest')}
      >Oldest first</button
    >
  </div>

  {#each groups as group (group.message.id)}
    {@const here = onScreen.has(group.message.id)}
    <section class="chat-files__group" aria-label="{groupLabel(group)}, {when(group.message.created)}">
      <h3 class="chat-files__head" class:here>
        <Icon name={groupIcon(group)} size="xs" /><span>{groupLabel(group)} · {when(group.message.created)}</span>
        {#if here}<small>on screen</small>{/if}
      </h3>
      <ul class="chat-files__grid">
        {#each group.files as file (file.hash)}
          {@const name = fileName(file)}
          <li class="tile">
            {#if file.picture}
              <button class="tile__open" title="Show {name} larger" onclick={() => enlarge(file)}
                ><img use:storedPreview={file.hash} alt={name} /></button
              >
            {:else if file.file}
              <button
                class="tile__open tile__open--file"
                title={file.file.url ? `Save ${name}, downloaded from ${file.file.url}` : `Save ${name}`}
                onclick={() => saveOriginal(file.file!)}
                ><b>{fileTag(file.file)}</b><small>{name}</small></button
              >
            {/if}
            <button class="tile__go" title="Go to its message" aria-label="Go to the message with {name}" onclick={() => goTo(group, file)}
              ><Icon name="cont" size="xs" /></button
            >
          </li>
        {/each}
      </ul>
    </section>
  {:else}
    <p class="chat-files__none">
      No files in this chat yet. Pictures and files you attach, and what Nektar makes, show up here.
    </p>
  {/each}
</div>

{#if enlarged !== null && pictures.length}
  <Lightbox
    images={pictures.map((p) => p.file.hash)}
    bind:index={enlarged}
    {details}
    onclose={() => (enlarged = null)}
  />
{/if}

<style>
  .chat-files {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .chat-files__order {
    display: flex;
    width: auto;
    margin-bottom: 4px;
  }
  /* controls.css's .seg buttons, sharing the width */
  .chat-files__order button {
    flex: 1;
  }
  .chat-files__group {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .chat-files__head {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: 6px 2px 0;
    font-size: 12px;
    font-weight: 600;
    color: var(--ink-muted);
  }
  .chat-files__head > span {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .chat-files__head.here {
    color: var(--accent-text);
  }
  .chat-files__head small {
    font-size: inherit;
    font-weight: 500;
  }
  .chat-files__grid {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 6px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .tile {
    position: relative;
    aspect-ratio: 1;
  }
  .tile__open {
    display: block;
    width: 100%;
    height: 100%;
    padding: 0;
    border: 1px solid var(--line);
    border-radius: 10px;
    overflow: hidden;
    background: var(--surface-2);
    color: var(--ink);
    cursor: zoom-in;
  }
  .tile__open img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  .tile__open--file {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 6px;
    padding: 6px;
    cursor: pointer;
  }
  .tile__open--file b {
    font-size: 13px;
    font-weight: 900;
    letter-spacing: 0.04em;
  }
  .tile__open--file small {
    max-width: 100%;
    font-size: 11px;
    color: var(--ink-muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .tile__open:hover,
  .tile__open:focus-visible {
    border-color: var(--accent);
  }
  /* to its message: on a tile the pointer is over or the focus is in; always on a touch screen */
  .tile__go {
    position: absolute;
    top: 5px;
    right: 5px;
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
    opacity: 0;
    transition: opacity var(--dur);
  }
  .tile:hover .tile__go,
  .tile:focus-within .tile__go {
    opacity: 1;
  }
  @media (hover: none) {
    .tile__go {
      opacity: 1;
    }
  }
  .chat-files__none {
    margin: 12px 4px;
    font-size: 13px;
    line-height: 1.5;
    color: var(--ink-muted);
  }
</style>
