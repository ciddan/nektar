<script lang="ts">
  // Deleting a project deletes the projects inside it, for good, and puts every chat in any of them
  // in the bin, so it asks first, saying what goes where: the projects inside it, and the chats,
  // chat by chat, that wait in the bin.
  import { binProject } from './bin.svelte'
  import ConfirmDialog from './ConfirmDialog.svelte'
  import Icon from './Icon.svelte'
  import { when } from './chat-list'
  import { inside, pathOf } from './project-tree'
  import {
    answeringIn,
    chatsIn,
    chatsUnder,
    projects,
    projectsUnder,
    type Project,
  } from './projects.svelte'
  import { settings } from './settings.svelte'

  /** chats listed by name; the rest are counted */
  const LISTED = 5

  let dialog: ConfirmDialog<Project>
  let project = $state<Project | null>(null)

  const chats = $derived(project ? chatsUnder(project.id) : [])
  /** the projects inside it, at any depth */
  const under = $derived(project ? projectsUnder(project.id) : [])
  const count = $derived(chats.length === 1 ? '1 chat' : `${chats.length} chats`)
  const busy = $derived(!!project && answeringIn(project.id))

  const days = $derived(settings.binDays === 1 ? '1 day' : `${settings.binDays} days`)

  const title = $derived.by(() => {
    if (!project) return ''
    if (!under.length) return `Delete “${project.name}”?`
    const projectCount = under.length === 1 ? '1 project' : `${under.length} projects`
    return `Delete “${project.name}” and ${projectCount} inside?`
  })

  /** what happens to what it holds */
  const what = $derived.by(() => {
    const projectsGo = under.length
      ? 'The projects inside it are deleted for good.'
      : 'The project is deleted for good.'
    if (!chats.length) return projectsGo
    const theChats = chats.length === 1 ? 'Its chat goes' : `Its ${count} go`
    return `${projectsGo} ${theChats} to the bin, where you can restore them for ${days}, into Chats.`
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

  export const open = (which: Project) => dialog.ask(which)
</script>

<ConfirmDialog
  bind:this={dialog}
  bind:of={project}
  kind="project-delete"
  width={460}
  stacked
  described
  go={under.length ? 'Delete projects' : 'Delete project'}
  icon="trash"
  danger="solid"
  ready={!busy}
  onconfirm={(which) => binProject(which.id)}
>
  {#snippet children(_, ids)}
    <div class="project-delete__head">
      <span class="project-delete__icon"><Icon name="trash" /></span>
      <div>
        <h2 class="h2" id={ids.title}>{title}</h2>
        <p class="sub" id={ids.about}>{what}</p>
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
      <div class="project-delete__chats" aria-label="Chats that go to the bin">
        <div class="project-delete__label">
          {chats.length === 1 ? 'The chat that goes to the bin' : `The ${count} that go to the bin`}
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
    {#if busy}
      <p class="notice" role="status">
        Nektar is answering in one of these chats. Delete waits until it’s done.
      </p>
    {/if}
  {/snippet}
</ConfirmDialog>

<style>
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
  .notice {
    margin: 0;
  }
</style>
