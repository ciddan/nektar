<script lang="ts">
  // The name of a project being made, in the list where it will be: at the top of the projects,
  // or first inside the project it's made in. Enter makes it, Escape or an empty name doesn't. A
  // project made from a chat's "New project…" takes that chat in.
  import Icon from './Icon.svelte'
  import { makeProject, moveInto, projects, type MovedNotice } from './projects.svelte'

  let { onmoved }: { onmoved: (notice: MovedNotice) => void } = $props()

  function focusOnShow(node: HTMLElement) {
    node.focus()
  }

  function finish(input: HTMLInputElement, keep: boolean) {
    const naming = projects.naming
    if (!naming) return
    projects.naming = null
    if (!keep) return
    const made = makeProject(input.value, naming.parentId)
    const chat = naming.chat
    if (!made || !chat) return
    const from = chat.projectId ?? null
    moveInto(chat, made.id)
    onmoved({ kind: 'chat', to: made.id, undo: () => moveInto(chat, from) })
  }
</script>

<div class="navname">
  <span class="navname__folder"><Icon name="folder" size="sm" /></span>
  <input
    class="navname__input"
    aria-label="Project name"
    placeholder="Project name"
    maxlength="200"
    use:focusOnShow
    onkeydown={(event) => {
      if (event.key === 'Enter') finish(event.currentTarget, true)
      if (event.key === 'Escape') {
        event.stopPropagation()
        finish(event.currentTarget, false)
      }
    }}
    onblur={(event) => finish(event.currentTarget, true)}
  />
</div>
<p class="navname__hint">Enter makes it · Esc cancels</p>

<style>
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
</style>
