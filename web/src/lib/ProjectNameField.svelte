<script lang="ts">
  // The name of a project being made, in the list where it will be: at the top of the projects,
  // or first inside the project it's made in. Enter makes it, Escape or an empty name doesn't. A
  // project made from a chat's "New project…" takes that chat in.
  import Icon from './Icon.svelte'
  import InlineEdit from './InlineEdit.svelte'
  import { makeProject, moveInto, projects, type MovedNotice } from './projects.svelte'

  let { onmoved }: { onmoved: (notice: MovedNotice) => void } = $props()

  function make(name: string) {
    const naming = projects.naming
    if (!naming) return
    projects.naming = null
    const made = makeProject(name, naming.parentId)
    const chat = naming.chat
    if (!made || !chat) return
    const from = chat.projectId ?? null
    moveInto(chat, made.id)
    onmoved({ kind: 'chat', to: made.id, undo: () => moveInto(chat, from) })
  }
</script>

<div class="navname">
  <span class="navname__folder"><Icon name="folder" size="sm" /></span>
  <InlineEdit
    label="Project name"
    placeholder="Project name"
    value=""
    maxlength={200}
    blur="save"
    onsave={make}
    oncancel={() => (projects.naming = null)}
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
  .navname__hint {
    margin: 0;
    padding: 0 10px 6px 45px;
    color: var(--ink-muted);
    font-size: 11.5px;
  }
</style>
