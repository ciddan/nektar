<script lang="ts" module>
  export interface Series {
    name: string
    color: string
  }

  export interface Column {
    label: string
    /** one value per series, in the series' order */
    values: number[]
  }
</script>

<script lang="ts">
  // Columns, one per item, stacked when there are several series. Bars are at most 24 px wide,
  // grow from one baseline, have a 4 px rounded top and a 2 px gap between stacked parts.
  // Each column is its own hover and focus target, showing every part's value.
  import { hideTip, showTip, type TipRow } from './tooltip.svelte'

  let {
    columns,
    series,
    format,
    height = 130,
    label,
  }: {
    columns: Column[]
    series: Series[]
    format: (v: number) => string
    height?: number
    /** what the chart shows, for screen readers */
    label: string
  } = $props()

  const BAR_MAX = 24
  const GAP = 2
  const RADIUS = 4
  const TOP_PAD = 6

  let width = $state(0)

  const peak = $derived(Math.max(1e-9, ...columns.map((c) => c.values.reduce((a, b) => a + b, 0))))
  const slot = $derived(columns.length ? width / columns.length : 0)
  const barWidth = $derived(Math.max(2, Math.min(BAR_MAX, slot - GAP)))
  const scale = $derived((height - TOP_PAD) / peak)

  /** a rectangle with its top corners rounded */
  function topRounded(x: number, y: number, w: number, h: number) {
    const r = Math.min(RADIUS, h, w / 2)
    return `M${x},${y + h}V${y + r}Q${x},${y} ${x + r},${y}H${x + w - r}Q${x + w},${y} ${x + w},${y + r}V${y + h}Z`
  }

  interface Part {
    d: string
    color: string
  }

  /** a column's parts from the baseline up, each but the lowest shortened by the gap */
  function parts(c: Column, i: number): Part[] {
    const x = i * slot + (slot - barWidth) / 2
    let base = height
    const top = c.values.findLastIndex((v) => v * scale >= 0.5)
    const out: Part[] = []
    c.values.forEach((v, k) => {
      let h = v * scale
      if (h < 0.5) return
      const y = base - h
      base = y
      if (out.length) h -= GAP // the surface gap under this part
      if (h <= 0) return
      out.push({
        d: k === top ? topRounded(x, y, barWidth, h) : `M${x},${y}h${barWidth}v${h}h${-barWidth}Z`,
        color: series[k]!.color,
      })
    })
    return out
  }

  function tipFor(e: PointerEvent | FocusEvent, c: Column) {
    const total = c.values.reduce((a, b) => a + b, 0)
    const rows: TipRow[] = series.map((s, k) => ({ color: s.color, value: format(c.values[k] ?? 0), name: s.name }))
    if (series.length > 1) rows.push({ value: format(total), name: 'total' })
    showTip(e, c.label, rows)
  }
</script>

<div class="cols" bind:clientWidth={width} style:height="{height}px">
  {#if width}
    <svg {width} {height} role="img" aria-label={label}>
      <line x1="0" x2={width} y1={height - 0.5} y2={height - 0.5} stroke="var(--chart-axis)" />
      {#each columns as c, i (i)}
        <!-- svelte-ignore a11y_no_noninteractive_tabindex: each part takes keyboard focus so its tooltip can be read without a mouse -->
        <g
          class="cols__col"
          role="graphics-symbol"
          tabindex="0"
          aria-label="{c.label}: {series.map((s, k) => `${s.name} ${format(c.values[k] ?? 0)}`).join(', ')}"
          onpointermove={(e) => tipFor(e, c)}
          onpointerleave={hideTip}
          onfocus={(e) => tipFor(e, c)}
          onblur={hideTip}
        >
          <rect x={i * slot} y="0" width={slot} {height} fill="transparent" />
          {#each parts(c, i) as p, k (k)}
            <path d={p.d} fill={p.color} />
          {/each}
        </g>
      {/each}
    </svg>
  {/if}
</div>

<style>
  .cols {
    width: 100%;
  }
  svg {
    display: block;
    overflow: visible;
  }
  .cols__col {
    outline: none;
  }
  .cols__col:hover path,
  .cols__col:focus-visible path {
    filter: brightness(1.18);
  }
</style>
