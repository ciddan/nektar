<script lang="ts">
  // The Monitor: what the runner of the model in use is doing now (Overview) and where each
  // turn's time went (Profiling). Both read the same numbers, polled once a second while this view is open.
  import { onMount } from 'svelte'
  import Tooltip from '../lib/charts/Tooltip.svelte'
  import { monitor, watch } from '../lib/monitor/monitor.svelte'
  import Overview from '../lib/monitor/Overview.svelte'
  import Profiling from '../lib/monitor/Profiling.svelte'
  import { load, save } from '../lib/util'

  type Tab = 'overview' | 'profiling'
  const TABS: { key: Tab; text: string }[] = [
    { key: 'overview', text: 'Overview' },
    { key: 'profiling', text: 'Profiling' },
  ]
  const TAB_KEY = 'nektar.monitorTab'

  let tab = $state<Tab>(load<Tab>(TAB_KEY) ?? 'overview')
  $effect(() => {
    save(TAB_KEY, tab)
  })

  onMount(watch)

  const online = $derived(!monitor.error && monitor.health !== null)
</script>

<div class="page__body">
  <div class="wrap">
    <div class="row">
      <div class="tabs" role="tablist" aria-label="Monitor sections">
        {#each TABS as t (t.key)}
          <button
            class="tab"
            role="tab"
            aria-selected={tab === t.key}
            onclick={() => (tab = t.key)}>{t.text}</button
          >
        {/each}
      </div>
      <span class="spacer"></span>
      <span class="status" data-ok={String(online)}>
        <i></i>{monitor.error ? `Can't reach the server: ${monitor.error}` : online ? 'Live, every second' : 'Connecting'}
      </span>
    </div>
    {#if tab === 'overview'}
      <Overview />
    {:else}
      <Profiling />
    {/if}
  </div>
</div>

<Tooltip />
