<script lang="ts">
  // A chat in the conversation list: its title and marks, and its menu from ⋯, a right-click or
  // a long press, where it's renamed, moved to a project, exported or deleted. A mouse drags it
  // onto a project (list-drag.svelte.ts).
  import { chat } from './chat.svelte'
  import { when } from './chat-list'
  import {
    deleteConv,
    fromStored,
    openConv,
    renameListed,
    store,
    type Conv,
    type ConvSummary,
  } from './convs.svelte'
  import { hasDraft } from './drafts.svelte'
  import { exportJson, exportMarkdown } from './export'
  import Icon from './Icon.svelte'
  import { jobsIn } from './jobs.svelte'
  import { drag, listDrag } from './list-drag.svelte'
  import { longPress } from './long-press'
  import {
    chatsUnder,
    moveInto,
    openPath,
    pathName,
    projects,
    projectTree,
    type MovedNotice,
  } from './projects.svelte'
  import { go } from './router.svelte'
  import RowMenu, { type MenuItem } from './RowMenu.svelte'
  import { settings } from './settings.svelte'
  import { getConversation } from './store-api'

  let {
    c,
    onmoved,
    showPath = false,
  }: {
    c: ConvSummary
    /** it was moved by a drag or the menu */
    onmoved: (notice: MovedNotice) => void
    /** say which projects it is in: in search results, where the list isn't grouped */
    showPath?: boolean
  } = $props()

  /** the projects it is in, from the top: "Thesis / Chapter 1" */
  const path = $derived(pathName(c))

  /** a reply is being written in it, so it can't be deleted yet */
  const answering = $derived(chat.busy && store.answering?.id === c.id)
  /** something happened in it while it wasn't shown: Nektar looked at a picture it made */
  const unread = $derived(!!c.unread && c.id !== store.cur?.id && !answering)
  /** saved, or on its way: a new chat with nothing in it has nothing to act on yet */
  const saved = $derived(
    c.id !== store.cur?.id || !!store.cur.messages.length || store.convs.some((e) => e.id === c.id),
  )

  /** the row asks whether to delete it: a misclick deletes nothing */
  let asking = $state(false)
  let renaming = $state(false)
  let menuAt = $state<{ x: number; y: number } | null>(null)
  let error = $state('')
  let row = $state<HTMLDivElement>()

  function open() {
    if (asking || renaming) return
    void openConv(c.id)
    go('chat')
  }

  function menuFrom(button: HTMLElement) {
    const box = button.getBoundingClientRect()
    menuAt = menuAt ? null : { x: box.left, y: box.bottom + 4 }
  }

  function menuAtPointer(event: MouseEvent) {
    if (!saved) return
    event.preventDefault()
    menuAt = { x: event.clientX, y: event.clientY }
  }

  function moveTo(projectId: string | null) {
    const from = c.projectId ?? null
    const conv = c
    moveInto(conv, projectId)
    onmoved({ kind: 'chat', to: projectId, undo: () => moveInto(conv, from) })
  }

  /** The chat whole, for a file: the open one as it is here, another from the server. */
  async function whole(): Promise<Conv> {
    return store.cur?.id === c.id ? store.cur : fromStored(await getConversation(c.id))
  }

  async function exportAs(kind: 'md' | 'json') {
    error = ''
    try {
      const conv = await whole()
      await (kind === 'md' ? exportMarkdown(conv) : exportJson(conv, settings.model))
    } catch {
      error = 'Couldn’t export the conversation.'
    }
  }

  const items = $derived.by((): MenuItem[] => {
    const here = c.projectId ?? null
    const places: MenuItem[] = projectTree().map(({ project: p, depth }) =>
      p.id === here
        ? { label: p.name, icon: 'check', note: 'here now', disabled: true, indent: depth }
        : {
            label: p.name,
            icon: 'folder',
            note: String(chatsUnder(p.id).length),
            indent: depth,
            onselect: () => moveTo(p.id),
          },
    )
    if (here)
      places.push({ label: 'Take out of project', icon: 'folder-out', onselect: () => moveTo(null) })
    places.push({
      label: 'New project…',
      icon: 'folder-plus',
      onselect: () => (projects.naming = { parentId: null, chat: c }),
    })
    const list: MenuItem[] = [
      { label: 'Rename', icon: 'edit', onselect: () => (renaming = true) },
      {
        label: 'Move to project',
        icon: 'folder',
        heading: `Move “${c.title}” to`,
        items: places,
      },
      {
        label: 'Export',
        icon: 'download',
        items: [
          { label: 'Markdown (.md)', icon: 'file', onselect: () => void exportAs('md') },
          { label: 'JSON (.json)', icon: 'file', onselect: () => void exportAs('json') },
        ],
      },
    ]
    if (!answering)
      list.push({ label: 'Delete', icon: 'trash', danger: true, onselect: () => (asking = true) })
    return list
  })

  function remove(event: Event) {
    event.stopPropagation()
    asking = false
    deleteConv(c.id)
  }

  function cancel(event: Event) {
    event.stopPropagation()
    asking = false
  }

  function cancelOnEscape(event: KeyboardEvent) {
    if (event.key === 'Escape') cancel(event)
  }

  function focusOnShow(node: HTMLElement) {
    node.focus()
  }

  function focusAndSelect(input: HTMLInputElement) {
    input.focus()
    input.select()
  }

  function finishRename(input: HTMLInputElement, keep: boolean) {
    if (!renaming) return
    renaming = false
    if (keep) renameListed(c.id, input.value)
  }
</script>

{#if asking && !answering}
  <div class="navsession navsession--ask" role="group" aria-label="Delete {c.title}?">
    <span title={c.title}>Delete this chat?</span>
    <button class="sbtn navask__delete" onclick={remove} onkeydown={cancelOnEscape}>Delete</button>
    <button class="sbtn" use:focusOnShow onclick={cancel} onkeydown={cancelOnEscape}>Cancel</button>
  </div>
{:else if renaming}
  <div class="navsession navsession--rename">
    <input
      class="navrename"
      aria-label="Chat name"
      value={c.title}
      maxlength="200"
      use:focusAndSelect
      onkeydown={(event) => {
        if (event.key === 'Enter') finishRename(event.currentTarget, true)
        if (event.key === 'Escape') {
          event.stopPropagation()
          finishRename(event.currentTarget, false)
        }
      }}
      onblur={(event) => finishRename(event.currentTarget, true)}
    />
  </div>
{:else}
  <div
    class="navsession"
    class:is-current={c.id === store.cur?.id}
    class:is-unread={unread}
    class:is-dragged={drag.active && drag.kind === 'chat' && drag.id === c.id}
    class:has-menu={!!menuAt}
    role="button"
    tabindex="0"
    onclick={open}
    onkeydown={(event) => event.key === 'Enter' && open()}
    oncontextmenu={menuAtPointer}
    bind:this={row}
    use:longPress={() => {
      if (saved && row && !menuAt) menuFrom(row)
    }}
    use:listDrag={{
      kind: 'chat',
      id: c.id,
      title: c.title,
      from: c.projectId ?? '',
      ondrop: (over) => {
        if (over === 'loose' && c.projectId) moveTo(null)
        else if (over.startsWith('project:') && over.slice(8) !== c.projectId) moveTo(over.slice(8))
      },
      onhover: (project) => openPath(project),
    }}
  >
    <span>{c.title}</span>
    {#if showPath && path}<small class="navpath" title="In {path}">{path}</small>{/if}
    {#if hasDraft(c)}<em class="navdraft" title="A message written here, not sent yet">Draft</em>{/if}
    {#if c.queued}<em class="navdraft" title="Messages waiting to be sent here">Queued {c.queued}</em>{/if}
    {#if jobsIn(c.id).some((j) => !j.landed)}
      <span class="nav-making" title="A picture is being made in this chat"
        ><Icon name="image" size="xs" /></span
      >
    {/if}
    {#if unread}
      <i class="nav-unread" title="Something new in this chat"></i>
    {/if}
    <small>{when(c.updated)}</small>
    {#if answering}
      <i class="nav-answering" title="Nektar is answering in this chat"></i>
    {/if}
    {#if saved}
      <button
        class="convmore"
        title="More actions"
        aria-label="More actions for {c.title}"
        aria-haspopup="menu"
        aria-expanded={!!menuAt}
        onclick={(event) => {
          event.stopPropagation()
          menuFrom(event.currentTarget)
        }}><Icon name="more" size="sm" /></button
      >
    {/if}
  </div>
{/if}
{#if error}<p class="notice row-error" role="alert">{error}</p>{/if}
{#if menuAt}
  <RowMenu
    {items}
    at={menuAt}
    title={c.title}
    subtitle={path || 'Not in a project'}
    onclose={() => (menuAt = null)}
  />
{/if}

<style>
  .navsession {
    position: relative;
    /* a row is pressed and dragged, not selected */
    user-select: none;
    -webkit-user-select: none;
    display: flex;
    align-items: center;
    gap: 10px;
    height: 36px;
    padding: 0 10px;
    border-radius: 10px;
    font-size: 13.5px;
    color: var(--ink-soft);
    cursor: pointer;
    white-space: nowrap;
  }
  .navsession:hover,
  .navsession.has-menu {
    background: var(--surface-2);
  }
  .navsession.is-current {
    background: var(--surface-2);
    color: var(--ink);
    font-weight: 600;
  }
  .navsession span:first-child {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .navsession small {
    color: var(--ink-muted);
    font-size: 11.5px;
  }
  /* in search results, the projects it is in */
  .navsession .navpath {
    flex: 0 1 auto;
    min-width: 0;
    max-width: 45%;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .navsession.is-unread > span:first-child {
    color: var(--ink);
    font-weight: 600;
  }
  /* the row being dragged stays in its place, dashed, until it's dropped */
  .navsession.is-dragged {
    opacity: 0.55;
    outline: 1.5px dashed var(--line);
    outline-offset: -1.5px;
  }
  /* a picture being made in the background, and something new: beside the time */
  .nav-making {
    display: inline-flex;
    color: var(--accent-text);
  }
  .nav-unread {
    flex: none;
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--accent);
  }
  /* a chat with a message written and not sent, as messaging apps mark one */
  .navdraft {
    color: var(--accent-text);
    font-size: 11.5px;
    font-style: normal;
    font-weight: 600;
  }
  .navsession:hover small,
  .navsession.has-menu small,
  .navsession:focus-within small {
    visibility: hidden;
  }
  .convmore {
    display: none;
    place-items: center;
    position: absolute;
    right: 6px;
    top: 50%;
    transform: translateY(-50%);
    width: 24px;
    height: 24px;
    border: 0;
    border-radius: 6px;
    background: var(--surface-3);
    color: var(--ink-muted);
    cursor: pointer;
  }
  .convmore:hover {
    color: var(--ink);
  }
  .navsession:hover .convmore,
  .navsession.has-menu .convmore,
  .navsession:focus-within .convmore {
    display: grid;
  }
  /* a chat asking whether to delete it, in its own row */
  .navsession--ask {
    gap: 6px;
    padding-right: 6px;
    background: var(--surface-2);
    cursor: default;
  }
  .navsession--ask span {
    font-size: 12.5px;
  }
  .navsession--ask .sbtn {
    height: 26px;
    padding: 0 9px;
    font-size: 12px;
  }
  .navask__delete {
    color: var(--del);
  }
  .navsession--rename {
    padding: 0 2px;
    cursor: default;
  }
  .navrename {
    width: 100%;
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
  .nav-answering {
    position: absolute;
    right: 10px;
    top: 50%;
    width: 7px;
    height: 7px;
    margin-top: -3.5px;
    border-radius: 50%;
    background: var(--accent);
    animation: answering 1.2s ease-in-out infinite;
  }
  .navsession:hover .nav-answering,
  .navsession.has-menu .nav-answering {
    display: none;
  }
  @keyframes answering {
    50% {
      opacity: 0.3;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .nav-answering {
      animation: none;
    }
  }
  .row-error {
    margin: 2px 0 4px;
    white-space: normal;
  }
  /* On a phone there's no hover: ⋯ is always there, after the time, a thumb's size. */
  @media (max-width: 700px) {
    .convmore {
      position: static;
      display: grid;
      transform: none;
      width: 32px;
      height: 32px;
      margin-right: -6px;
      background: transparent;
      flex: none;
    }
    /* inherit, not visible: a row tapped keeps its hover and focus, and visible would show its
       time over the chat once the drawer closes */
    .navsession:hover small,
    .navsession:focus-within small {
      visibility: inherit;
    }
    .nav-answering {
      position: static;
      margin: 0;
      flex: none;
    }
    .navsession:hover .nav-answering {
      display: block;
    }
  }
</style>
