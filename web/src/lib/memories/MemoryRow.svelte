<script lang="ts">
  // One memory of Settings' list: its line, where it applies, when it changed and the chat it came
  // from; opened, its details. Edited in place, and removed, which the list offers to undo.
  import { store } from '../convs.svelte'
  import Icon from '../Icon.svelte'
  import { editMemory, placeName } from '../memories.svelte'
  import type { Memory } from '../server-types'
  import MemoryEditor from './MemoryEditor.svelte'

  let {
    memory,
    leftOut,
    onremove,
  }: {
    memory: Memory
    /** a chat where the list is shown isn't given it: it doesn't fit */
    leftOut: boolean
    onremove: () => void
  } = $props()

  let editing = $state(false)
  const changed = $derived(new Date(memory.updated))
  const chat = $derived(store.convs.find((c) => c.id === memory.conversation)?.title ?? 'a chat')
</script>

<li class="memory">
  {#if editing}
    <MemoryEditor
      {memory}
      save="Save"
      onsave={(edited) => editMemory(memory.id, edited)}
      onclose={() => (editing = false)}
    />
  {:else}
    <div class="memory__head">
      <p class="memory__line">{memory.line}</p>
      <button class="btn-icon" title="Edit" aria-label="Edit: {memory.line}" onclick={() => (editing = true)}
        ><Icon name="edit" size="sm" /></button
      >
      <button class="btn-icon" title="Remove" aria-label="Remove: {memory.line}" onclick={onremove}
        ><Icon name="trash" size="sm" /></button
      >
    </div>
    {#if memory.details}
      <details>
        <summary>Details</summary>
        <p class="memory__details">{memory.details}</p>
      </details>
    {/if}
    <p class="memory__meta">
      <span>{placeName(memory.project_id)}</span>
      <span title={changed.toLocaleString()}>{changed.toLocaleDateString()}</span>
      {#if memory.conversation}
        <a href="#chat/{encodeURIComponent(memory.conversation)}">From {chat}</a>
      {/if}
      {#if leftOut}
        <span class="left" title="The memories take more tokens than Settings gives them. The model still finds it by searching."
          >Doesn't fit at a chat's start</span
        >
      {/if}
    </p>
  {/if}
</li>

<style>
  .memory {
    display: grid;
    gap: 4px;
    padding: 10px 8px 10px 12px;
    font-size: 13px;
  }
  .memory__head {
    display: flex;
    align-items: flex-start;
    gap: 2px;
  }
  .memory__head .btn-icon {
    flex: none;
    width: 30px;
    height: 30px;
  }
  .memory p {
    margin: 0;
    overflow-wrap: anywhere;
  }
  .memory__line {
    flex: 1;
    min-width: 0;
    padding-top: 5px;
    font-size: 14px;
    color: var(--ink);
  }
  summary {
    width: max-content;
    cursor: pointer;
    color: var(--ink-muted);
  }
  .memory__details {
    padding: 4px 0 4px 14px;
    color: var(--ink-soft);
    white-space: pre-wrap;
  }
  .memory__meta {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 12px;
    font-size: 12px;
    color: var(--ink-muted);
  }
  .memory__meta a {
    color: var(--accent-text);
  }
  .left {
    color: var(--warn-text);
  }
</style>
