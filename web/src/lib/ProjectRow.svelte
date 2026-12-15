<script lang="ts">
  // A project in the conversation list: a folder that folds, with what's in it under it when
  // open: the projects inside it, then its chats, newest first. Its + starts a chat in it; its
  // menu (⋯, a right-click, a long press) starts one too, makes a project inside it, moves it into
  // another, renames it in place, or deletes it with everything inside. A chat dragged onto it goes
  // in; a mouse drags it before, after or into another project.
  import ChatRow from './ChatRow.svelte'
  import { store } from './convs.svelte'
  import Icon from './Icon.svelte'
  import { drag, listDrag } from './list-drag.svelte'
  import { longPress } from './long-press'
  import { inside, parentAt, placeFrom, type Place } from './project-tree'
  import ProjectNameField from './ProjectNameField.svelte'
  // the projects inside it are rows of their own, as Svelte nests a component: by importing it
  // oxlint-disable-next-line import/no-self-import
  import ProjectRow from './ProjectRow.svelte'
  import {
    canMove,
    chatsIn,
    chatsUnder,
    deleteProject,
    isOpen,
    isUnder,
    placeProject,
    projects,
    projectsIn,
    projectsUnder,
    projectTree,
    renameProject,
    roomInside,
    setOpen,
    undoProjectMove,
    type MovedNotice,
    type Project,
  } from './projects.svelte'
  import { startNewChat } from './router.svelte'
  import RowMenu, { type MenuItem } from './RowMenu.svelte'

  let {
    project,
    depth,
    onmoved,
    onaskdelete,
  }: {
    project: Project
    /** how deep it is: 1 at the top */
    depth: number
    onmoved: (notice: MovedNotice) => void
    /** Delete project… on one with something in it: the modal that says what goes */
    onaskdelete: (project: Project) => void
  } = $props()

  /** the projects directly inside it, in the user's order */
  const children = $derived(projectsIn(project.id))
  /** its own chats, newest first */
  const chats = $derived(chatsIn(project.id))
  /** every chat inside it, at any depth: what its count says and what deleting it takes */
  const allChats = $derived(chatsUnder(project.id))
  const allProjects = $derived(projectsUnder(project.id))
  const open = $derived(isOpen(project.id))
  /** it holds the open chat, at any depth */
  const holds = $derived(isUnder(store.cur, project.id))
  /** folded, with something new in a chat inside */
  const unread = $derived(!open && allChats.some((c) => c.unread && c.id !== store.cur?.id))
  /** what's dragged over it would go inside it */
  const target = $derived(
    drag.active &&
      ((drag.kind === 'chat' &&
        drag.over === `project:${project.id}` &&
        drag.from !== project.id) ||
        (drag.kind === 'project' && drag.over === `into:${project.id}`)),
  )
  const count = $derived(allChats.length === 1 ? '1 chat' : `${allChats.length} chats`)

  let renaming = $state(false)
  /** an empty project asks in its row, as a chat does */
  let asking = $state(false)
  let menuAt = $state<{ x: number; y: number } | null>(null)
  let row = $state<HTMLDivElement>()

  function newChat() {
    setOpen(project.id, true)
    startNewChat(project.id)
  }

  function newProjectInside() {
    setOpen(project.id, true)
    projects.naming = { parentId: project.id, chat: null }
  }

  function askDelete() {
    if (allChats.length || allProjects.length) onaskdelete(project)
    else asking = true
  }

  /** Puts it at `place`, and says where it went when that's another project. */
  function moveTo(place: Place) {
    const move = placeProject(project.id, place)
    if (move) onmoved({ kind: 'project', to: move.to, undo: () => undoProjectMove(move) })
  }

  /** Whether a drag may put it there: never inside itself, nor too deep. */
  function accepts(over: string) {
    const place = placeFrom(over)
    return !!place && canMove(project.id, parentAt(projects.list, place))
  }

  /** Move to project ▸: every project but itself and those inside it, as a tree. */
  const places = $derived.by((): MenuItem[] => {
    const own = new Set([project.id, ...allProjects.map((p) => p.id)])
    const list: MenuItem[] = projectTree()
      .filter(({ project: p }) => !own.has(p.id))
      .map(({ project: p, depth: indent }) => {
        if (p.id === project.parentId)
          return { label: p.name, icon: 'check', note: 'here now', disabled: true, indent }
        if (!canMove(project.id, p.id))
          return { label: p.name, icon: 'folder', note: 'too deep', disabled: true, indent }
        return { label: p.name, icon: 'folder', indent, onselect: () => moveTo({ into: p.id }) }
      })
    if (project.parentId) {
      const first = projectsIn(null)[0]
      list.push({
        label: 'Move to the top',
        icon: 'folder-out',
        onselect: () => moveTo(first ? { before: first.id } : { end: true }),
      })
    }
    if (!list.length)
      list.push({ label: 'No other projects yet', icon: 'folder', disabled: true })
    return list
  })

  const items = $derived<MenuItem[]>([
    { label: 'New chat in project', icon: 'plus', onselect: newChat },
    {
      label: 'New project inside',
      icon: 'folder-plus',
      disabled: !roomInside(project.id),
      note: roomInside(project.id) ? undefined : '3 levels at most',
      onselect: newProjectInside,
    },
    {
      label: 'Move to project',
      icon: 'folder',
      heading: `Move “${project.name}” to`,
      items: places,
    },
    { label: 'Rename', icon: 'edit', onselect: () => (renaming = true) },
    {
      label: 'Delete project…',
      icon: 'trash',
      danger: true,
      note: inside(allProjects.length, allChats.length),
      onselect: askDelete,
    },
  ])

  function menuFrom(element: HTMLElement) {
    const box = element.getBoundingClientRect()
    menuAt = menuAt ? null : { x: box.left, y: box.bottom + 4 }
  }

  function focusAndSelect(input: HTMLInputElement) {
    input.focus()
    input.select()
  }

  function finishRename(input: HTMLInputElement, keep: boolean) {
    if (!renaming) return
    renaming = false
    if (keep) renameProject(project.id, input.value)
  }

  function focusOnShow(node: HTMLElement) {
    node.focus()
  }

  function cancelOnEscape(event: KeyboardEvent) {
    if (event.key === 'Escape') {
      event.stopPropagation()
      asking = false
    }
  }
</script>

{#if asking}
  <div class="navsession navsession--ask proj-ask" role="group" aria-label="Delete {project.name}?">
    <span title={project.name}>Delete this project?</span>
    <button
      class="sbtn navask__delete"
      onclick={() => deleteProject(project.id)}
      onkeydown={cancelOnEscape}>Delete</button
    >
    <button class="sbtn" use:focusOnShow onclick={() => (asking = false)} onkeydown={cancelOnEscape}
      >Cancel</button
    >
  </div>
{:else if renaming}
  <div class="proj proj--rename">
    <span class="proj__chev"><Icon name={open ? 'chev' : 'chev-r'} size="xs" /></span>
    <span class="proj__folder"><Icon name="folder" size="sm" /></span>
    <input
      class="proj__name-input"
      aria-label="New name for {project.name}"
      value={project.name}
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
    class="proj"
    class:holds
    class:is-target={target}
    class:has-menu={!!menuAt}
    class:is-dragged={drag.active && drag.kind === 'project' && drag.id === project.id}
    class:drop-before={drag.active && drag.kind === 'project' && drag.over === `before:${project.id}`}
    class:drop-after={drag.active && drag.kind === 'project' && drag.over === `after:${project.id}`}
    role="button"
    tabindex="0"
    aria-expanded={open}
    data-drop="project:{project.id}"
    data-project-row={project.id}
    data-project-open={open && (children.length || chats.length) ? '' : undefined}
    bind:this={row}
    onclick={() => setOpen(project.id, !open)}
    onkeydown={(event) => {
      if (event.key === 'Enter' || event.key === ' ') {
        event.preventDefault()
        setOpen(project.id, !open)
      }
    }}
    oncontextmenu={(event) => {
      event.preventDefault()
      menuAt = { x: event.clientX, y: event.clientY }
    }}
    use:longPress={() => {
      if (row && !menuAt) menuFrom(row)
    }}
    use:listDrag={{
      kind: 'project',
      id: project.id,
      title: project.name,
      accepts,
      onhover: (id) => setOpen(id, true),
      ondrop: (over) => {
        const place = placeFrom(over)
        if (place) moveTo(place)
      },
    }}
  >
    <span class="proj__chev"><Icon name={open ? 'chev' : 'chev-r'} size="xs" /></span>
    <span class="proj__folder"><Icon name="folder" size="sm" /></span>
    <span class="proj__name">{project.name}</span>
    {#if target}
      <span class="proj__here">Move here</span>
    {:else}
      {#if unread}<i class="proj__unread" title="Something new in a chat in this project"></i>{/if}
      <small class="proj__count" aria-label={count}>{allChats.length}</small>
    {/if}
    <span class="proj__acts">
      <button
        class="proj__btn proj__new"
        title="New chat in this project"
        aria-label="New chat in {project.name}"
        onclick={(event) => {
          event.stopPropagation()
          newChat()
        }}><Icon name="plus" size="xs" /></button
      >
      <button
        class="proj__btn"
        title="Project actions"
        aria-label="Actions for {project.name}"
        aria-haspopup="menu"
        aria-expanded={!!menuAt}
        onclick={(event) => {
          event.stopPropagation()
          menuFrom(event.currentTarget)
        }}><Icon name="more" size="sm" /></button
      >
    </span>
  </div>
{/if}
{#if open}
  <div class="proj__chats" data-drop="project:{project.id}" data-depth={depth}>
    {#if projects.naming?.parentId === project.id}
      <ProjectNameField {onmoved} />
    {/if}
    {#each children as child (child.id)}
      <ProjectRow project={child} depth={depth + 1} {onmoved} {onaskdelete} />
    {/each}
    {#each chats as c (c.id)}
      <ChatRow {c} {onmoved} />
    {:else}
      {#if !children.length}
        <p class="proj__empty">No chats yet. Drag one here, or use + to start one.</p>
      {/if}
    {/each}
  </div>
{/if}
{#if menuAt}
  <RowMenu
    {items}
    at={menuAt}
    title={project.name}
    subtitle={inside(allProjects.length, allChats.length)}
    onclose={() => (menuAt = null)}
  />
{/if}

<style>
  .proj {
    position: relative;
    /* a row is pressed and dragged, not selected */
    user-select: none;
    -webkit-user-select: none;
    display: flex;
    align-items: center;
    gap: 7px;
    height: 36px;
    padding: 0 8px 0 4px;
    border-radius: 10px;
    color: var(--ink);
    font-size: 13.5px;
    font-weight: 600;
    white-space: nowrap;
    cursor: pointer;
  }
  .proj:hover,
  .proj.has-menu {
    background: var(--surface-2);
  }
  .proj__chev,
  .proj__folder {
    display: inline-flex;
    flex: none;
    color: var(--ink-muted);
  }
  /* the folder of the open chat's project */
  .proj.holds .proj__folder {
    color: var(--accent-text);
  }
  .proj__name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .proj__count {
    color: var(--ink-muted);
    font-size: 11.5px;
    font-weight: 500;
  }
  .proj__unread {
    flex: none;
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--accent);
  }
  /* + and ⋯, in place of the count while the pointer is on the row */
  .proj__acts {
    display: none;
    gap: 3px;
  }
  .proj:hover .proj__acts,
  .proj.has-menu .proj__acts,
  .proj:focus-within .proj__acts {
    display: flex;
  }
  .proj:hover .proj__count,
  .proj.has-menu .proj__count,
  .proj:focus-within .proj__count {
    display: none;
  }
  .proj__btn {
    display: grid;
    place-items: center;
    width: 24px;
    height: 24px;
    border: 0;
    border-radius: 6px;
    background: var(--surface-3);
    color: var(--ink-muted);
    cursor: pointer;
  }
  .proj__btn:hover {
    color: var(--ink);
  }
  /* a chat dragged over it lands in it */
  .proj.is-target {
    background: var(--accent-tint);
    box-shadow: inset 0 0 0 1.5px var(--accent);
  }
  .proj.is-target .proj__folder {
    color: var(--accent-text);
  }
  .proj__here {
    color: var(--accent-text);
    font-size: 11.5px;
    font-weight: 700;
  }
  .proj.is-target .proj__acts {
    display: none;
  }
  /* a project being dragged, and the line where it would land */
  .proj.is-dragged {
    opacity: 0.55;
  }
  .proj.drop-before::before,
  .proj.drop-after::after {
    content: '';
    position: absolute;
    left: 6px;
    right: 6px;
    top: -2px;
    height: 2px;
    border-radius: 1px;
    background: var(--accent);
  }
  .proj.drop-after::after {
    top: auto;
    bottom: -2px;
  }
  .proj--rename {
    cursor: default;
  }
  .proj__name-input {
    flex: 1;
    min-width: 0;
    height: 32px;
    padding: 0 8px;
    border: 1.5px solid var(--accent);
    border-radius: 9px;
    outline: 0;
    background: var(--surface);
    color: var(--ink);
    font: inherit;
    font-weight: 500;
  }
  .proj__chats {
    display: flex;
    flex-direction: column;
    margin: 0 0 4px 13px;
    padding-left: 8px;
    border-left: 1px solid var(--line);
  }
  .proj__empty {
    margin: 0;
    padding: 6px 10px 8px;
    color: var(--ink-muted);
    font-size: 12.5px;
    white-space: normal;
  }
  .proj-ask {
    display: flex;
    align-items: center;
    gap: 6px;
    height: 36px;
    padding: 0 6px 0 10px;
    border-radius: 10px;
    background: var(--surface-2);
    font-size: 12.5px;
    white-space: nowrap;
  }
  .proj-ask span {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .proj-ask .sbtn {
    height: 26px;
    padding: 0 9px;
    font-size: 12px;
  }
  .proj-ask .navask__delete {
    color: var(--del);
  }
  /* On a phone there's no hover: ⋯ is always there; + is in its menu. */
  @media (max-width: 700px) {
    .proj__acts {
      display: flex;
    }
    .proj__new {
      display: none;
    }
    .proj__btn {
      width: 32px;
      height: 32px;
      margin-right: -4px;
      background: transparent;
    }
    .proj:hover .proj__count,
    .proj:focus-within .proj__count {
      display: inline;
    }
  }
</style>
