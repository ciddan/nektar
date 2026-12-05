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
