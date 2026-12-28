<script lang="ts">
  // What a reply asked to remember or forget, each a card under it (MemoryCard.svelte). One whose
  // record went, with its memory's project or on another Nektar, has none: the step says it.
  import { memories, readChange } from '../memories.svelte'
  import type { MemoryChange } from '../server-types'
  import MemoryCard from './MemoryCard.svelte'

  let { ids }: { ids: string[] } = $props()

  $effect(() => {
    for (const id of ids) void readChange(id)
  })

  const shown = $derived(
    ids.map((id) => memories.changes[id]).filter((c): c is MemoryChange => !!c),
  )
</script>

{#if shown.length}
  <div class="cards">
    {#each shown as change (change.id)}<MemoryCard {change} />{/each}
  </div>
{/if}

<style>
  .cards {
    display: grid;
    gap: 8px;
  }
</style>
