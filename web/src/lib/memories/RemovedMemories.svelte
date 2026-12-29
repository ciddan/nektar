<script lang="ts">
  // The memories removed, folded under Settings' list: each to restore, or to delete for good. They
  // go by themselves once they waited as long as a deleted chat does.
  import { goesIn } from '../bin-time'
  import Icon from '../Icon.svelte'
  import { deleteForGood, memories, restoreMemory } from '../memories.svelte'
  import { settings } from '../settings.svelte'
  import { errorMessage } from '../util'

  let problem = $state<string | null>(null)
  /** the one whose deletion for good waits for a second click */
  let confirming = $state<number | null>(null)

  async function run(work: Promise<unknown>) {
    problem = null
    confirming = null
    try {
      await work
    } catch (error) {
      problem = errorMessage(error)
    }
  }
</script>

{#if memories.removed.length}
  <details class="removed">
    <summary>Removed · {memories.removed.length}</summary>
    <ul aria-label="Removed memories">
      {#each memories.removed as memory (memory.id)}
        <li>
          <div>
            <p>{memory.line}</p>
            <small>Goes for good {goesIn(memory.removed ?? 0, settings.binDays, Date.now())}</small>
          </div>
          {#if confirming === memory.id}
            <button class="sbtn" onclick={() => run(deleteForGood(memory.id))}>Delete for good</button>
            <button class="sbtn" onclick={() => (confirming = null)}>Cancel</button>
          {:else}
            <button class="sbtn" aria-label="Restore: {memory.line}" onclick={() => run(restoreMemory(memory.id))}
              >Restore</button
            >
            <button
              class="btn-icon"
              title="Delete for good"
              aria-label="Delete for good: {memory.line}"
              onclick={() => (confirming = memory.id)}><Icon name="trash" size="sm" /></button
            >
          {/if}
        </li>
      {/each}
    </ul>
  </details>
{/if}
{#if problem}<p class="serve-problem" role="alert">{problem}</p>{/if}

<style>
  summary {
    cursor: pointer;
    font-size: 13px;
    font-weight: 700;
    color: var(--ink-soft);
  }
  ul {
    margin: 10px 0 0;
    padding: 0;
    list-style: none;
    border: 1px solid var(--line);
    border-radius: 12px;
  }
  li {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 8px 8px 8px 12px;
  }
  li + li {
    border-top: 1px solid var(--line-soft);
  }
  li div {
    flex: 1;
    min-width: 0;
  }
  p {
    margin: 0;
    font-size: 13px;
    overflow-wrap: anywhere;
  }
  small {
    font-size: 12px;
    color: var(--ink-muted);
  }
</style>
