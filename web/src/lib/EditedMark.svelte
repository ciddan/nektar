<script lang="ts">
  // "edited", on a message whose text was changed after it was sent or written.
  let { when }: { when: number | undefined } = $props()
</script>

{#if when}
  <span class="edited" title={`Edited ${new Date(when).toLocaleString()}`}>edited</span>
{/if}

<style>
  .edited {
    padding: 0 6px;
    font-size: 12px;
    color: var(--ink-muted);
  }
</style>
