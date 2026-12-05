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
