<script lang="ts" module>
  export interface Part {
    name: string
    value: number
    color: string
    /** the label colour inside the block (white, or near-black on a light fill) */
    ink: string
  }
</script>

<script lang="ts">
  // One whole split into its parts: a 28 px bar, each part a block with 4 px corners and a
  // 2 px gap, its share printed inside when it fits. Hover or focus gives name, amount and share.
  import { hideTip, showTip } from './tooltip.svelte'

  let { parts, format, label }: { parts: Part[]; format: (v: number) => string; label: string } =
    $props()

  const GAP = 2
  /** about the width of "100%" at 12 px, with room on both sides */
  const LABEL_ROOM = 44

  let width = $state(0)

  const total = $derived(parts.reduce((s, p) => s + p.value, 0))
  const shown = $derived(parts.filter((p) => p.value > 0))
  const pct = (p: Part) => Math.round((100 * p.value) / (total || 1)) + '%'

  // block widths, the gaps taken out of the whole
  const blocks = $derived.by(() => {
    const room = Math.max(0, width - GAP * (shown.length - 1))
    let x = 0
    return shown.map((p) => {
      const w = (room * p.value) / (total || 1)
      const b = { part: p, x, w }
      x += w + GAP
      return b
    })
  })

  function tipFor(e: PointerEvent | FocusEvent, p: Part) {
    showTip(e, p.name, [{ color: p.color, value: format(p.value), name: `${pct(p)} of ${format(total)}` }])
  }
</script>

<div class="split" bind:clientWidth={width} role="img" aria-label={label}>
  {#each blocks as b (b.part.name)}
    <!-- svelte-ignore a11y_no_noninteractive_tabindex: each part takes keyboard focus so its tooltip can be read without a mouse -->
    <span
      class="split__part"
      role="graphics-symbol"
      tabindex="0"
      aria-label="{b.part.name}: {format(b.part.value)}, {pct(b.part)}"
      style:left="{b.x}px"
      style:width="{b.w}px"
      style:background={b.part.color}
      style:color={b.part.ink}
      onpointermove={(e) => tipFor(e, b.part)}
      onpointerleave={hideTip}
      onfocus={(e) => tipFor(e, b.part)}
      onblur={hideTip}>{b.w >= LABEL_ROOM ? pct(b.part) : ''}</span
    >
  {/each}
</div>

<style>
  .split {
    position: relative;
    height: 28px;
    width: 100%;
  }
  .split__part {
    position: absolute;
    top: 0;
    height: 28px;
    box-sizing: border-box;
    overflow: hidden;
    border-radius: 4px;
    text-align: center;
    font-size: 12px;
    font-weight: 700;
    line-height: 28px;
    white-space: nowrap;
    outline: none;
  }
  .split__part:hover,
  .split__part:focus-visible {
    filter: brightness(1.15);
  }
</style>
