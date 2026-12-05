<script lang="ts">
  // A line over time. "area": the accent line with a light wash under it (the live speed chart).
  // "spark": a muted line ending in an accent dot (a stat card's trend). A crosshair follows the
  // pointer to the nearest point and the tooltip gives its value.
  import { hideTip, showTip } from './tooltip.svelte'

  let {
    values,
    labels,
    format,
    name,
    height = 32,
    variant = 'spark',
    slots = 0,
  }: {
    values: number[]
    /** each point's name in the tooltip (e.g. "turn 12", "30 s ago") */
    labels: string[]
    format: (v: number) => string
    /** what the value is */
    name: string
    height?: number
    variant?: 'spark' | 'area'
    /** fixed number of positions, the values filling the right end (a rolling window); 0: fit */
    slots?: number
  } = $props()

  const PAD = 5

  let width = $state(0)
  let hover = $state(-1)

  const n = $derived(Math.max(slots, values.length))
  const peak = $derived(Math.max(1e-9, ...values))
  const low = $derived(variant === 'area' ? 0 : Math.min(...values))
  const x = (i: number) => (n > 1 ? ((i + n - values.length) * (width - 2 * PAD)) / (n - 1) + PAD : width / 2)
  const y = (v: number) => height - PAD - ((v - low) / (peak - low || 1)) * (height - 2 * PAD)

  const line = $derived(values.map((v, i) => `${i ? 'L' : 'M'}${x(i).toFixed(1)},${y(v).toFixed(1)}`).join(''))
  const area = $derived(
    values.length > 1
      ? `${line}L${x(values.length - 1).toFixed(1)},${height}L${x(0).toFixed(1)},${height}Z`
      : '',
  )

  function onpointermove(e: PointerEvent) {
    if (values.length < 1) return
    const rect = (e.currentTarget as SVGElement).getBoundingClientRect()
    const px = e.clientX - rect.left
    let best = 0
    for (let i = 1; i < values.length; i++) if (Math.abs(x(i) - px) < Math.abs(x(best) - px)) best = i
    hover = best
    showTip(e, labels[best] ?? '', [{ value: format(values[best]!), name }])
  }

  function onpointerleave() {
    hover = -1
    hideTip()
  }
</script>

<div class="trend" bind:clientWidth={width} style:height="{height}px">
  {#if width && values.length > 1}
    <svg
      {width}
      {height}
      role="img"
      aria-label="{name}: latest {format(values.at(-1) ?? 0)}"
      {onpointermove}
      {onpointerleave}
    >
      {#if variant === 'area'}
        <path d={area} fill="var(--accent)" opacity="0.1" />
        <path d={line} class="trend__line" stroke="var(--accent)" />
      {:else}
        <path d={line} class="trend__line" stroke="var(--ink-muted)" />
        <circle
          cx={x(values.length - 1)}
          cy={y(values.at(-1)!)}
          r="4"
          fill="var(--accent)"
          stroke="var(--surface)"
          stroke-width="2"
        />
      {/if}
      {#if hover >= 0}
        <line x1={x(hover)} x2={x(hover)} y1="0" y2={height} stroke="var(--chart-axis)" />
        <circle cx={x(hover)} cy={y(values[hover]!)} r="4" fill="var(--accent)" stroke="var(--surface)" stroke-width="2" />
      {/if}
    </svg>
  {/if}
</div>

<style>
  .trend {
    width: 100%;
  }
  svg {
    display: block;
    overflow: visible;
  }
  .trend__line {
    fill: none;
    stroke-width: 2;
    stroke-linejoin: round;
    stroke-linecap: round;
  }
</style>
