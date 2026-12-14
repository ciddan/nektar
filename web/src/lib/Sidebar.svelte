<script lang="ts">
  import { mascotAct } from './mascot/mascot'
  import ChatRow from './ChatRow.svelte'
  import { group } from './chat-list'
  import {
    addConversation,
    refreshConversations,
    shownConversations,
    store,
    type ConvSummary,
  } from './convs.svelte'
  import DeleteProject from './DeleteProject.svelte'
  import Icon from './Icon.svelte'
  import { ImportError, importJson } from './import'
  import { drag } from './list-drag.svelte'
  import ProjectRow from './ProjectRow.svelte'
  import { makeProject, moveInto, projects } from './projects.svelte'
  import { go, startNewChat } from './router.svelte'
  import { settings } from './settings.svelte'

  let { onclose }: { onclose: () => void } = $props()

  let query = $state('')

  const list = $derived(shownConversations())
  /** while searching, every match in one list; else the chats in no project, under the projects */
  const searching = $derived(!!store.query.trim())
  const loose = $derived(searching ? list : list.filter((c) => !c.projectId))
  $effect(() => {
    const q = query.trim()
    const timer = setTimeout(() => void refreshConversations(q), 160)
    return () => clearTimeout(timer)
  })

  /** a project being named, at the top of the list; with `chat`, it goes in once it's made */
  let naming = $state<{ chat: ConvSummary | null } | null>(null)

  function focusOnShow(node: HTMLElement) {
    node.focus()
  }

  function finishNaming(input: HTMLInputElement, keep: boolean) {
    if (!naming) return
    const chat = naming.chat
    naming = null
    if (!keep) return
    const made = makeProject(input.value)
    if (made && chat) {
      const from = chat.projectId ?? null
      moveInto(chat, made.id)
      showMoved(chat, from)
    }
  }

  /** "Moved to …", with Undo, for a few seconds after a chat is moved */
  let moved = $state<{ chat: ConvSummary; from: string | null; to: string } | null>(null)
  let movedTimer: ReturnType<typeof setTimeout> | undefined

  function showMoved(chat: ConvSummary, from: string | null) {
    clearTimeout(movedTimer)
    const to = chat.projectId
      ? (projects.list.find((p) => p.id === chat.projectId)?.name ?? 'the project')
      : 'Chats'
    moved = { chat, from, to }
    movedTimer = setTimeout(() => (moved = null), 6000)
  }

  function undoMove() {
    if (!moved) return
    clearTimeout(movedTimer)
    moveInto(moved.chat, moved.from)
    moved = null
  }

  let deleteDialog = $state<DeleteProject>()

  let picker: HTMLInputElement
  let importing = $state(false)
  let importError = $state('')

  /** Makes a new conversation from an exported JSON file, and opens it. */
  async function importFile(event: Event & { currentTarget: HTMLInputElement }) {
    const file = event.currentTarget.files?.[0]
    event.currentTarget.value = '' // the same file can be picked again
    if (!file) return
    importing = true
    importError = ''
    try {
      addConversation(await importJson(file))
      go('chat')
    } catch (error) {
      importError =
        error instanceof ImportError ? error.message : 'Couldn’t import the conversation.'
    } finally {
      importing = false
    }
  }

  function startNew() {
    startNewChat()
    mascotAct('flap')
  }
</script>

<aside class="nav" aria-label="Conversations">
  <div class="nav__top">
    <span class="nav__brand">nektar</span>
    <button class="btn-icon" title="Close" onclick={onclose}><Icon name="panel" /></button>
  </div>
  <div class="nav__scroll">
    <button class="nav-new" title="Ctrl+Shift+O" onclick={startNew}><Icon name="plus-c" />New chat</button>
    <label class="navsearch">
      <Icon name="search" size="sm" />
      <input placeholder="Search conversations" bind:value={query} />
    </label>
    {#if !searching}
      <div class="navlabel">
        Projects
        <button
          class="btn-icon navlabel__btn"
          title="New project"
          aria-label="New project"
          onclick={() => (naming = { chat: null })}><Icon name="plus" size="sm" /></button
        >
      </div>
      {#if naming}
        <div class="navname">
          <span class="navname__folder"><Icon name="folder" size="sm" /></span>
          <input
            class="navname__input"
            aria-label="Project name"
            placeholder="Project name"
            maxlength="200"
            use:focusOnShow
            onkeydown={(event) => {
              if (event.key === 'Enter') finishNaming(event.currentTarget, true)
              if (event.key === 'Escape') {
                event.stopPropagation()
                finishNaming(event.currentTarget, false)
              }
            }}
            onblur={(event) => finishNaming(event.currentTarget, true)}
          />
        </div>
        <p class="navname__hint">Enter makes it · Esc cancels</p>
      {/if}
      <div class="navprojects">
        {#each projects.list as project, index (project.id)}
          <ProjectRow
            {project}
            {index}
            onmoved={showMoved}
            onnewproject={(chat) => (naming = { chat })}
            onaskdelete={(p) => deleteDialog?.open(p)}
          />
        {/each}
        <div
          class="navprojects__end"
          class:on={drag.active &&
            drag.kind === 'project' &&
            drag.over === `index:${projects.list.length}`}
        ></div>
      </div>
    {/if}
    <div
      class="navloose"
      class:is-target={drag.active && drag.kind === 'chat' && drag.over === 'loose' && !!drag.from}
      data-drop={searching ? undefined : 'loose'}
    >
      {#if !searching}
        <div class="navlabel navlabel--chats">
          Chats
          {#if drag.active && drag.kind === 'chat' && drag.over === 'loose' && drag.from}
            <span class="navloose__here">Take out of project</span>
          {/if}
        </div>
      {/if}
      {#each loose as c, i (c.id)}
        {#if i === 0 || group(c.updated) !== group(loose[i - 1]!.updated)}
          <div class="navlabel navlabel--day">{group(c.updated)}</div>
        {/if}
        <ChatRow {c} onmoved={showMoved} onnewproject={(chat) => (naming = { chat })} />
      {:else}
        <div class="navlabel navlabel--day">
          {searching ? 'No conversations' : list.length ? 'Every chat is in a project' : 'No conversations'}
        </div>
      {/each}
    </div>
    {#if moved}
      <div class="navmoved" role="status">
        <span>Moved to <b>{moved.to}</b></span>
        <button class="navmoved__undo" onclick={undoMove}>Undo</button>
      </div>
    {/if}
  </div>
  {#if drag.active}
    <div class="navghost" style:left="{drag.x + 14}px" style:top="{drag.y + 6}px" aria-hidden="true">
      <Icon name={drag.kind === 'project' ? 'folder' : 'chatb'} size="xs" />{drag.title}
    </div>
  {/if}
  <DeleteProject bind:this={deleteDialog} />
  <div class="nav__foot">
    {#if importError}<p class="notice import-error" role="alert">{importError}</p>{/if}
    <input
      bind:this={picker}
      type="file"
      accept=".json,application/json"
      hidden
      onchange={importFile}
    />
    <button class="navitem" disabled={importing} onclick={() => picker.click()}>
      <Icon name="upload" />
      <span class="navitem__text">{importing ? 'Importing…' : 'Import a chat'}</span>
    </button>
    <button
      class="navitem"
      onclick={() => (settings.theme = settings.theme === 'dark' ? 'light' : 'dark')}
    >
      <Icon name={settings.theme === 'dark' ? 'sun' : 'moon'} />
      <span class="navitem__text">{settings.theme === 'dark' ? 'Light theme' : 'Dark theme'}</span>
    </button>
  </div>
</aside>

<style>
  .nav {
    display: flex;
    flex-direction: column;
    min-width: 0;
    overflow: hidden;
    background: var(--surface);
    border-right: 1px solid var(--line);
  }
  :global(.app:not([data-nav='open'])) .nav {
    border-right: 0;
  }
  .nav__top {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 60px;
    padding: 0 14px 0 18px;
    flex: none;
  }
  .nav__brand {
    font-family: 'Bytesized', var(--mono);
    font-size: 28px;
    line-height: 1;
    flex: 1;
    margin-top: -3px;
    white-space: nowrap;
  }
  .nav__scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    overflow-x: hidden;
    padding: 6px 12px 14px;
    display: flex;
    flex-direction: column;
    gap: 6px;
    /* the list keeps its width while its column slides open, rather than reflow */
    min-width: var(--nav-w);
  }
  .nav-new {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    height: 44px;
    border: 0;
    border-radius: 13px;
    background: var(--accent);
    color: var(--accent-ink);
    font-weight: 700;
    font-size: 14px;
    cursor: pointer;
    margin-bottom: 12px;
    white-space: nowrap;
  }
  .nav-new:hover {
    background: var(--accent-hover);
  }
  .navlabel {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 8px 10px 4px;
    font-size: 12.5px;
    font-weight: 600;
    color: var(--ink-muted);
    white-space: nowrap;
  }
  /* the + beside "Projects", and the name of a project being made */
  .navlabel__btn {
    width: 26px;
    height: 26px;
    border-radius: 7px;
  }
  .navname {
    display: flex;
    align-items: center;
    gap: 7px;
    height: 40px;
    padding: 0 2px 0 22px;
  }
  .navname__folder {
    display: inline-flex;
    color: var(--accent-text);
  }
  .navname__input {
    flex: 1;
    min-width: 0;
    height: 34px;
    padding: 0 8px;
    border: 1.5px solid var(--accent);
    border-radius: 9px;
    outline: 0;
    background: var(--surface);
    color: var(--ink);
    font: inherit;
    font-size: 13.5px;
  }
  .navname__hint {
    margin: 0;
    padding: 0 10px 6px 45px;
    color: var(--ink-muted);
    font-size: 11.5px;
  }
  .navprojects {
    display: flex;
    flex-direction: column;
    gap: 1px;
  }
  /* where a project dragged below the last one lands */
  .navprojects__end {
    height: 2px;
    margin: 0 6px;
    border-radius: 1px;
  }
  .navprojects__end.on {
    background: var(--accent);
  }
  .navlabel--chats {
    margin-top: 6px;
  }
  .navlabel--day {
    padding-top: 6px;
    font-weight: 500;
  }
  /* the chats in no project: a chat dragged out of one lands here */
  .navloose {
    border-radius: 12px;
    padding-bottom: 4px;
  }
  .navloose.is-target {
    background: var(--accent-tint);
    box-shadow: inset 0 0 0 1.5px var(--accent);
  }
  .navloose.is-target .navlabel--chats {
    color: var(--accent-text);
  }
  .navloose__here {
    padding-right: 8px;
    font-size: 11.5px;
    font-weight: 700;
  }
  /* "Moved to …", with Undo */
  .navmoved {
    position: sticky;
    bottom: 0;
    z-index: 5;
    margin-top: auto;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 8px 8px 12px;
    border: 1px solid var(--line);
    border-radius: 12px;
    background: var(--surface-2);
    box-shadow: var(--sh-pop);
    color: var(--ink-soft);
    font-size: 13px;
  }
  .navmoved span {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .navmoved b {
    color: var(--ink);
  }
  .navmoved__undo {
    border: 0;
    border-radius: 8px;
    padding: 4px 8px;
    background: transparent;
    color: var(--accent-text);
    font-weight: 700;
    cursor: pointer;
  }
  .navmoved__undo:hover {
    background: var(--surface-3);
  }
  /* what's being dragged, under the pointer */
  .navghost {
    position: fixed;
    z-index: 60;
    display: flex;
    align-items: center;
    gap: 8px;
    max-width: 240px;
    height: 34px;
    padding: 0 12px;
    border-radius: 10px;
    background: var(--surface-3);
    box-shadow: var(--sh-pop);
    color: var(--ink);
    font-size: 13.5px;
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    pointer-events: none;
    transform: rotate(-1.5deg);
  }
  .nav__foot {
    flex: none;
    padding: 10px 12px 12px;
    border-top: 1px solid var(--line);
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: var(--nav-w);
  }
  /* On a phone the list is a drawer as wide as the page, which doesn't slide: the list and its
     foot fit its width, and its close button is a thumb's size. */
  @media (max-width: 700px) {
    .nav__scroll,
    .nav__foot {
      min-width: 0;
    }
    .nav__top .btn-icon {
      width: 40px;
      height: 40px;
    }
  }
  .navitem {
    display: flex;
    align-items: center;
    gap: 11px;
    width: 100%;
    height: 40px;
    padding: 0 10px;
    border: 0;
    border-radius: 11px;
    background: transparent;
    color: var(--ink-soft);
    font-weight: 500;
    font-size: 14px;
    cursor: pointer;
    text-align: left;
    text-decoration: none;
    white-space: nowrap;
  }
  .navitem:disabled {
    cursor: progress;
    opacity: 0.6;
  }
  .import-error {
    margin: 0 0 6px;
    white-space: normal;
  }
  .navitem:hover {
    background: var(--surface-2);
    color: var(--ink);
  }
  /* Icon.svelte's svg */
  .navitem :global(.ic) {
    color: var(--icon);
  }
  .navitem__text {
    flex: 1;
  }
</style>
