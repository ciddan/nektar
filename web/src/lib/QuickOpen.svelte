<script lang="ts">
  // The quick-open box: Ctrl+Shift+P, or Ctrl+K (⌘ on a Mac), opens it to go to a chat by
  // typing. With nothing typed it lists the chats last viewed, then the others by activity;
  // typing finds chats by title and by the names of the projects they are in. The arrows move
  // the highlight, Enter opens the chat, Escape closes the box. The words inside messages are the
  // sidebar search's: the last row hands what is typed to it. Not on a phone's width, where the
  // sidebar's search is the way.
  import { tick, untrack } from 'svelte'
  import { openConv, store } from './convs.svelte'
  import type { ConvSummary } from './conv-types'
  import {
    commandKey,
    listedChats,
    loadListedChats,
    onMac,
    quickOpen,
  } from './chat-switch.svelte'
  import Icon from './Icon.svelte'
  import { pathName } from './projects.svelte'
  import { matchChats, recentFirst, step } from './recent-chats'
  import { go } from './router.svelte'
  import { settings } from './settings.svelte'
  import SwitchRow from './SwitchRow.svelte'
  import { viewport } from './viewport.svelte'

  let {
    onsearch,
  }: {
    /** search the messages for what is typed, in the sidebar */
    onsearch: (text: string) => void
  } = $props()

  /** a row: a chat, or the last one, which searches the messages */
  type Option = { kind: 'chat'; chat: ConvSummary } | { kind: 'search' }

  let query = $state('')
  let active = $state(0)
  let input = $state<HTMLInputElement>()
  let list = $state<HTMLElement>()
  /** what had the focus before the box opened: it gets it back when the box closes */
  let before: HTMLElement | null = null

  const ordered = $derived(recentFirst(settings.recentChats, listedChats()))
  const found = $derived(matchChats(ordered, query, pathName))
  const options = $derived.by((): Option[] => {
    const chats = found.map((chat): Option => ({ kind: 'chat', chat }))
    return query.trim() ? [...chats, { kind: 'search' }] : chats
  })
  /** how many of the rows are recent chats, with nothing typed: a heading goes above the rest */
  const recentCount = $derived(
    query.trim() ? 0 : ordered.filter((c) => settings.recentChats.includes(c.id)).length,
  )

  // the highlighted row stays in sight as the keys move it
  $effect(() => {
    list?.querySelector(`#quick-${active}`)?.scrollIntoView({ block: 'nearest' })
  })

  /** Ctrl+Shift+P, or Ctrl+K (⌘ on a Mac). */
  function openKey(e: KeyboardEvent) {
    const held = (onMac ? e.metaKey : e.ctrlKey) && !e.altKey
    const key = e.key.toLowerCase()
    return held && ((e.shiftKey && key === 'p') || (!e.shiftKey && key === 'k'))
  }

  // Opened, by the keys or by the sidebar's hint: empty, with the whole list, and the caret in it.
  $effect(() => {
    if (!quickOpen.open) return
    untrack(() => {
      before = document.activeElement instanceof HTMLElement ? document.activeElement : null
      query = ''
      void loadListedChats()
      input?.focus()
    })
  })

  /** Closes the box; the focus goes back where it was, unless `keepFocus`. */
  function close(keepFocus = false) {
    quickOpen.open = false
    if (!keepFocus) before?.focus()
    before = null
  }

  function choose(option: Option | undefined) {
    if (!option) return
    if (option.kind === 'search') {
      close(true)
      onsearch(query.trim())
      return
    }
    close(true)
    void openConv(option.chat.id)
    go('chat')
    // ready to write in the chat, as after Ctrl+Shift+O
    void tick().then(() =>
      document.querySelector<HTMLTextAreaElement>('.composer textarea')?.focus(),
    )
  }

  function onwindowkey(e: KeyboardEvent) {
    if (viewport.narrow || !openKey(e)) return
    e.preventDefault()
    e.stopPropagation()
    if (e.repeat) return
    if (quickOpen.open) close()
    else quickOpen.open = true
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault()
      active = step(active, e.key === 'ArrowDown' ? 1 : -1, options.length)
    } else if (e.key === 'Tab' && !e.ctrlKey) {
      // the focus stays in the box: Tab moves the highlight, as in the message box's pickers
      e.preventDefault()
      active = step(active, e.shiftKey ? -1 : 1, options.length)
    } else if (e.key === 'Enter') {
      e.preventDefault()
      choose(options[active])
    } else if (e.key === 'Escape') {
      e.preventDefault()
      e.stopPropagation()
      close()
    }
  }

  /** With nothing typed the chat before this one is highlighted, so Enter goes back to it as a
   * tap of Ctrl+Tab does; with something typed, the best match. */
  function highlightFirst() {
    const first = options[0]
    const openFirst = first?.kind === 'chat' && first.chat.id === store.cur?.id
    active = !query.trim() && openFirst && options.length > 1 ? 1 : 0
  }

  // again when the box opens and as the text changes, not when the list changes under it
  $effect(() => {
    void query
    void quickOpen.open
    untrack(highlightFirst)
  })
</script>

<svelte:window onkeydowncapture={onwindowkey} />

{#if quickOpen.open}
  <div class="quick-scrim" role="presentation" onmousedown={() => close()}></div>
  <div class="quick" role="dialog" aria-modal="true" aria-label="Go to a chat">
    <div class="quick__input">
      <Icon name="search" />
      <input
        bind:this={input}
        bind:value={query}
        placeholder="Go to a chat…"
        aria-label="Go to a chat"
        role="combobox"
        aria-expanded="true"
        aria-controls="quick-list"
        aria-activedescendant={options.length ? `quick-${active}` : undefined}
        autocomplete="off"
        spellcheck="false"
        {onkeydown}
      />
      <kbd>Esc</kbd>
    </div>
    <div class="quick__list" id="quick-list" role="listbox" aria-label="Chats" bind:this={list}>
      {#if !options.length}
        <p class="quick__empty">No chats yet.</p>
      {/if}
      {#each options as option, i (option.kind === 'chat' ? option.chat.id : 'search')}
        {#if i === 0 && recentCount}
          <div class="quick__heading" aria-hidden="true">Recent</div>
        {:else if i === recentCount && recentCount && option.kind === 'chat'}
          <div class="quick__heading" aria-hidden="true">Other chats</div>
        {/if}
        {#if option.kind === 'search' && !found.length}
          <p class="quick__empty">No chat’s title or project has “{query.trim()}”.</p>
        {/if}
        <div
          id="quick-{i}"
          class="quick__row"
          class:quick__row--search={option.kind === 'search'}
          role="option"
          tabindex="-1"
          aria-selected={i === active}
          onmousedown={(e) => e.preventDefault()}
          onmousemove={() => (active = i)}
          onclick={() => choose(option)}
          onkeydown={() => {}}
        >
          {#if option.kind === 'chat'}
            <SwitchRow c={option.chat} {query} />
          {:else}
            <Icon name="search" size="sm" />
            <span class="quick__search">Search messages for “{query.trim()}” in the sidebar</span>
          {/if}
        </div>
      {/each}
    </div>
    <div class="quick__foot">
      <span><kbd>↑</kbd><kbd>↓</kbd> move</span>
      <span><kbd>Enter</kbd> open</span>
      <span><kbd>Esc</kbd> close</span>
      <span class="quick__keys"><kbd>{commandKey}</kbd><kbd>K</kbd> opens this anywhere</span>
    </div>
  </div>
{/if}

<style>
  .quick-scrim {
    position: fixed;
    inset: 0;
    z-index: 60;
    background: rgba(0, 0, 0, 0.35);
  }
  .quick {
    position: fixed;
    z-index: 61;
    top: 64px;
    left: 50%;
    width: min(620px, calc(100vw - 32px));
    transform: translateX(-50%);
    overflow: hidden;
    border: 1px solid var(--line);
    border-radius: 14px;
    background: var(--surface);
    box-shadow: var(--sh-pop);
  }
  .quick__input {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 52px;
    padding: 0 14px;
    border-bottom: 1px solid var(--line-soft);
    color: var(--ink-muted);
  }
  .quick__input input {
    flex: 1;
    min-width: 0;
    border: 0;
    outline: 0;
    background: transparent;
    color: var(--ink);
    font: 400 16px/1.5 var(--font);
  }
  .quick__input input::placeholder {
    color: var(--ink-muted);
  }
  .quick__list {
    max-height: min(440px, 60vh);
    overflow-y: auto;
    padding: 6px;
  }
  .quick__heading {
    padding: 8px 10px 2px;
    font-size: 11.5px;
    font-weight: 600;
    color: var(--ink-muted);
  }
  .quick__empty {
    margin: 0;
    padding: 10px;
    font-size: 13.5px;
    color: var(--ink-muted);
  }
  .quick__row {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 40px;
    padding: 0 10px;
    border-radius: 9px;
    font-size: 14px;
    color: var(--ink-soft);
    cursor: pointer;
  }
  .quick__row[aria-selected='true'] {
    background: var(--accent-tint);
    color: var(--ink);
  }
  .quick__row[aria-selected='true'] :global(.switchrow__icon) {
    color: var(--accent-text);
  }
  .quick__row--search {
    color: var(--ink-muted);
  }
  .quick__search {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .quick__foot {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 14px;
    padding: 8px 14px;
    border-top: 1px solid var(--line-soft);
    font-size: 12px;
    color: var(--ink-muted);
  }
  .quick__keys {
    margin-left: auto;
  }
  :global([data-theme='light']) .quick-scrim {
    background: rgba(15, 23, 42, 0.18);
  }
</style>
