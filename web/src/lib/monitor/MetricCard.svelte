<script lang="ts">
  // A stat card: the last turn's value, with its trend over the recent turns.
  import Trend from '../charts/Trend.svelte'
  import Icon from '../Icon.svelte'

  let {
    label,
    icon,
    value,
    unit,
    sub = '',
    trend,
    trendLabels,
    format,
  }: {
    label: string
    icon: string
    value: string
    unit: string
    sub?: string
    trend: number[]
    trendLabels: string[]
    format: (v: number) => string
  } = $props()
</script>

<div class="card metric">
  <div class="metric__label"><Icon name={icon} />{label}</div>
  <div><span class="metric__value">{value}</span><span class="metric__unit">{unit}</span></div>
  <div class="metric__sub">{sub}</div>
  <div class="mspark">
    <Trend values={trend} labels={trendLabels} {format} name={unit ? `${label} (${unit})` : label} />
  </div>
</div>

<style>
  .metric {
    min-width: 0;
    min-height: 168px;
    padding: 16px 18px;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .metric__label {
    display: flex;
    align-items: center;
    gap: 7px;
    font-size: 12px;
    font-weight: 600;
    color: var(--ink-muted);
  }
  /* Icon.svelte's svg */
  .metric__label :global(.ic) {
    width: 16px;
    height: 16px;
  }
  .metric__value {
    font-weight: 900;
    font-size: clamp(22px, 2.3vw, 32px);
    line-height: 1;
    font-variant-numeric: tabular-nums;
  }
  .metric__unit {
    font-weight: 500;
    font-size: 12.5px;
    color: var(--ink-muted);
    margin-left: 4px;
  }
  .metric__sub {
    font-size: 12px;
    color: var(--ink-muted);
  }
  .mspark {
    margin-top: auto;
    height: 32px;
  }
  /* Trend.svelte's chart */
  .mspark :global(svg) {
    display: block;
    width: 100%;
    height: 32px;
    overflow: visible;
  }
</style>
