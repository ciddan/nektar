<script lang="ts">
  // Deleting a project deletes everything inside it, the projects in it and every chat in any of
  // them, so it asks with more than a row's quick confirm: what goes, project by project and chat
  // by chat, and a box to tick before Delete can be pressed. Cancel has the focus.
  import { tick } from 'svelte'
  import Icon from './Icon.svelte'
  import { when } from './chat-list'
  import { inside, pathOf } from './project-tree'
  import {
    answeringIn,
    chatsIn,
    chatsUnder,
    deleteProject,
    projects,
    projectsUnder,
    type Project,
  } from './projects.svelte'

  /** chats listed by name; the rest are counted */
  const LISTED = 5

  let dialog = $state<HTMLDialogElement>()
  let cancel = $state<HTMLButtonElement>()
  let project = $state<Project | null>(null)
  let sure = $state(false)

  const chats = $derived(project ? chatsUnder(project.id) : [])
  /** the projects inside it, at any depth */
  const under = $derived(project ? projectsUnder(project.id) : [])
  const count = $derived(chats.length === 1 ? '1 chat' : `${chats.length} chats`)
  const busy = $derived(!!project && answeringIn(project.id))

  const title = $derived.by(() => {
    if (!project) return ''
    if (!under.length) return `Delete “${project.name}” and its ${count}?`
    const projectCount = under.length === 1 ? '1 project' : `${under.length} projects`
    return chats.length
      ? `Delete “${project.name}”, ${projectCount} and ${count} inside?`
      : `Delete “${project.name}” and ${projectCount} inside?`
  })

  /** A project inside the one being deleted, named from there down: "Chapter 1 / Notes". */
  function below(inner: Project) {
    const path = pathOf(projects.list, inner.id)
    const from = path.findIndex((p) => p.id === project?.id)
    return path
      .slice(from + 1)
      .map((p) => p.name)
      .join(' / ')
  }

  export function open(which: Project) {
    project = which
    sure = false
    dialog?.showModal()
    // its buttons show once it has a project
    void tick().then(() => cancel?.focus())
  }

  function remove() {
    if (!project || !sure || busy) return
    deleteProject(project.id)
    dialog?.close()
  }
</script>

<dialog
  class="card project-delete"
  aria-labelledby="project-delete-title"
  aria-describedby="project-delete-what"
  bind:this={dialog}
  onclose={() => (project = null)}
>
  {#if project}
    <div class="project-delete__head">
      <span class="project-delete__icon"><Icon name="trash" /></span>
      <div>
        <h2 class="h2" id="project-delete-title">{title}</h2>
        <p class="sub" id="project-delete-what">
          {under.length ? 'Every project and chat in it goes' : 'Every chat in it goes'}, with the
          chats’ messages, branches, drafts and the files only those chats use. This can’t be undone.
        </p>
      </div>
    </div>
    {#if under.length}
      <div class="project-delete__chats" aria-label="Projects that will be deleted">
        <div class="project-delete__label">
          {under.length === 1
            ? 'The project inside it'
            : `The ${under.length} projects inside it`}
        </div>
        <ul>
          {#each under as inner (inner.id)}
            <li class="project-delete__project">
              <Icon name="folder" size="xs" /><span>{below(inner)}</span><small
                >{inside(0, chatsIn(inner.id).length)}</small
              >
            </li>
          {/each}
        </ul>
      </div>
    {/if}
    {#if chats.length}
      <div class="project-delete__chats" aria-label="Chats that will be deleted">
        <div class="project-delete__label">
          {chats.length === 1 ? 'The chat that will be deleted' : `The ${count} that will be deleted`}
        </div>
        <ul>
          {#each chats.slice(0, LISTED) as c (c.id)}
            <li><span>{c.title}</span><small>{when(c.updated)}</small></li>
          {/each}
        </ul>
        {#if chats.length > LISTED}
          <p class="project-delete__more">
            and {chats.length - LISTED} more: {chats
              .slice(LISTED)
              .map((c) => c.title)
              .join(', ')}
          </p>
        {/if}
      </div>
    {/if}
    <p class="project-delete__keep">
      {under.length
        ? 'To keep a chat or a project, move it out of this one first.'
        : 'To keep a chat, move it out of the project first.'}
    </p>
    {#if busy}
      <p class="notice" role="status">
        Nektar is answering in one of these chats. Delete waits until it’s done.
      </p>
    {/if}
    <label class="project-delete__sure">
      <input type="checkbox" bind:checked={sure} />
      <span>
        {#if under.length}
          Yes, delete all of it: {inside(under.length, chats.length)}
        {:else}
          Yes, delete {chats.length === 1 ? 'the chat' : `all ${count}`}
        {/if}
      </span>
    </label>
    <div class="row">
      <button class="sbtn" bind:this={cancel} onclick={() => dialog?.close()}>Cancel</button>
      <button class="sbtn project-delete__go" disabled={!sure || busy} onclick={remove}>
        <Icon name="trash" size="sm" />{under.length
          ? 'Delete project and all inside'
          : `Delete project and ${count}`}
      </button>
    </div>
  {/if}
</dialog>

<style>
  .project-delete {
    width: min(460px, calc(100vw - 32px));
    color: var(--ink);
    overflow-wrap: anywhere;
  }
  .project-delete[open] {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }
  .project-delete::backdrop {
    background: #0008;
  }
  .project-delete__head {
    display: flex;
    gap: 12px;
    align-items: flex-start;
  }
  .project-delete__icon {
    display: grid;
    place-items: center;
    flex: none;
    width: 40px;
    height: 40px;
    border-radius: 12px;
    background: var(--warn-tint);
    color: var(--del);
  }
  .project-delete__chats {
    border: 1px solid var(--line);
    border-radius: 12px;
    background: var(--surface-2);
    color: var(--ink-soft);
    font-size: 13px;
  }
  .project-delete__label {
    padding: 8px 12px 6px;
    color: var(--ink-muted);
    font-size: 11.5px;
    font-weight: 600;
  }
  .project-delete__chats ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .project-delete__chats li {
    display: flex;
    gap: 10px;
    padding: 6px 12px;
    border-top: 1px solid var(--line-soft);
  }
  .project-delete__chats li span {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .project-delete__chats li.project-delete__project {
    align-items: center;
    gap: 7px;
    color: var(--ink);
  }
  .project-delete__chats small {
    color: var(--ink-muted);
    font-size: 11.5px;
  }
  .project-delete__more {
    margin: 0;
    padding: 6px 12px 8px;
    border-top: 1px solid var(--line-soft);
    color: var(--ink-muted);
  }
  .project-delete__keep {
    margin: 0;
    padding: 9px 12px;
    border-radius: 10px;
    background: var(--warn-tint);
    color: var(--warn-text);
    font-size: 13px;
  }
  .project-delete .notice {
    margin: 0;
  }
  .project-delete__sure {
    display: flex;
    gap: 10px;
    align-items: center;
    font-size: 14px;
    cursor: pointer;
  }
  .project-delete__sure input {
    width: 16px;
    height: 16px;
    accent-color: var(--del);
  }
  .project-delete .row {
    justify-content: flex-end;
  }
  /* the one button on the page that deletes many chats: red, once the box is ticked */
  .project-delete__go:not(:disabled) {
    background: var(--del);
    border-color: var(--del);
    color: var(--bg);
  }
  .project-delete__go:not(:disabled):hover {
    background: color-mix(in srgb, var(--del) 88%, var(--ink));
    color: var(--bg);
  }
</style>
