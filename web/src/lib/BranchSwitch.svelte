<script lang="ts">
  // Moves between a message and the others beside it, each its own branch: a reply written
  // again, or a question sent again.
  import { showBranch, store } from './convs.svelte'
  import type { Msg } from './conv-types'
  import { answeringHere } from './turn-state.svelte'
  import Icon from './Icon.svelte'

  let { msg, siblings }: { msg: Msg; siblings: Msg[] } = $props()

  const at = $derived(siblings.indexOf(msg))
  // a reply being written here goes on in the shown branch
  const locked = $derived(answeringHere())

  function show(k: number) {
    const conv = store.cur
    const other = siblings[k]
    if (conv && other && !locked) showBranch(conv, other)
  }
</script>

{#if siblings.length > 1 && at >= 0}
  <div class="branch-switch" role="group" aria-label="Versions of this message">
    <button
      class="btn-icon prev"
      title="Previous version"
      disabled={locked || at === 0}
      onclick={() => show(at - 1)}><Icon name="chev" size="sm" /></button
    >
    <span class="count">{at + 1}/{siblings.length}</span>
    <button
      class="btn-icon next"
      title="Next version"
      disabled={locked || at === siblings.length - 1}
      onclick={() => show(at + 1)}><Icon name="chev" size="sm" /></button
    >
  </div>
{/if}

<style>
  .branch-switch {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    color: var(--ink-muted);
    font-size: 12.5px;
    font-variant-numeric: tabular-nums;
  }
  .branch-switch .btn-icon {
    width: 28px;
    height: 28px;
  }
  .prev :global(.ic) {
    rotate: 90deg;
  }
  .next :global(.ic) {
    rotate: -90deg;
  }
  .count {
    min-width: 2.5em;
    text-align: center;
  }
</style>
