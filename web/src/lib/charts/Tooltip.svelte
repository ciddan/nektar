<script lang="ts">
  import { tip } from './tooltip.svelte'

  let box: HTMLDivElement | undefined = $state()

  // beside the pointer, kept inside the window
  const pos = $derived.by(() => {
    const w = box?.offsetWidth ?? 160
    const h = box?.offsetHeight ?? 60
    const left = Math.min(tip.x + 14, innerWidth - w - 8)
    const top = tip.y - h - 12 < 8 ? tip.y + 16 : tip.y - h - 12
    return { left, top }
  })
</script>

{#if tip.open}
  <div class="charttip" bind:this={box} style:left="{pos.left}px" style:top="{pos.top}px" role="tooltip">
    {#if tip.title}<div class="charttip__title">{tip.title}</div>{/if}
    {#each tip.rows as row, i (i)}
      <div class="charttip__row">
        {#if row.color}<i class="charttip__key" style:background={row.color}></i>{/if}
        <b>{row.value}</b><span>{row.name}</span>
      </div>
    {/each}
  </div>
{/if}

<style>
  /* the charts' shared tooltip: values lead, names follow, line keys */
  .charttip {
    position: fixed;
    z-index: 60;
    pointer-events: none;
    min-width: 140px;
    padding: 8px 10px;
    border: 1px solid var(--line);
    border-radius: 10px;
    background: var(--surface);
    box-shadow: var(--sh-pop);
    font-size: 12px;
    color: var(--ink-muted);
  }
  .charttip__title {
    margin-bottom: 4px;
    font-weight: 600;
    color: var(--ink-soft);
  }
  .charttip__row {
    display: flex;
    align-items: center;
    gap: 8px;
    white-space: nowrap;
  }
  .charttip__row b {
    color: var(--ink);
    font-variant-numeric: tabular-nums;
  }
  .charttip__key {
    width: 12px;
    height: 2px;
    border-radius: 1px;
    flex: none;
  }
</style>
