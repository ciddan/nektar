<script lang="ts">
  // Deleting a project deletes every chat in it, so it asks with more than a row's quick confirm:
  // what goes, chat by chat, and a box to tick before Delete can be pressed. Cancel has the focus.
  import { tick } from 'svelte'
  import Icon from './Icon.svelte'
  import { when } from './chat-list'
  import { answeringIn, chatsIn, deleteProject, type Project } from './projects.svelte'

  /** chats listed by name; the rest are counted */
  const LISTED = 5

  let dialog = $state<HTMLDialogElement>()
  let cancel = $state<HTMLButtonElement>()
  let project = $state<Project | null>(null)
  let sure = $state(false)

  const chats = $derived(project ? chatsIn(project.id) : [])
  const count = $derived(chats.length === 1 ? '1 chat' : `${chats.length} chats`)
  const busy = $derived(!!project && answeringIn(project.id))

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
        <h2 class="h2" id="project-delete-title">Delete “{project.name}” and its {count}?</h2>
        <p class="sub" id="project-delete-what">
          Every chat in it goes, with its messages, branches, drafts and the files only those chats
          use. This can’t be undone.
        </p>
      </div>
    </div>
    <div class="project-delete__chats">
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
    <p class="project-delete__keep">To keep a chat, move it out of the project first.</p>
    {#if busy}
      <p class="notice" role="status">
        Nektar is answering in one of these chats. Delete waits until it’s done.
      </p>
    {/if}
    <label class="project-delete__sure">
      <input type="checkbox" bind:checked={sure} />
      <span>Yes, delete {chats.length === 1 ? 'the chat' : `all ${count}`}</span>
    </label>
    <div class="row">
      <button class="sbtn" bind:this={cancel} onclick={() => dialog?.close()}>Cancel</button>
      <button class="sbtn project-delete__go" disabled={!sure || busy} onclick={remove}>
        <Icon name="trash" size="sm" />Delete project and {count}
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
