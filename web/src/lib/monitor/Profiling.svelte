<script lang="ts">
  // Where each turn's time went, in the phases the runners report, and how fast it wrote.
  import Columns from '../charts/Columns.svelte'
  import SplitBar from '../charts/SplitBar.svelte'
  import { modelName } from '../engine.svelte'
  import { runnerInfo } from '../runners'
  import { fmt, nf } from '../util'
  import { monitor } from './monitor.svelte'
  import { PHASES, type PhaseKey, type ProfiledTurn } from './phases'

  /** turns in the per-turn charts */
  const CHART_TURNS = 30
  /** turns in the table */
  const TABLE_TURNS = 12

  const turns = $derived(monitor.turns)
  const last = $derived(turns.at(-1))
  const charted = $derived(turns.slice(-CHART_TURNS))
  const firstCharted = $derived(turns.length - charted.length + 1)

  const seconds = (v: number) => (v < 10 ? fmt(v, 2) : fmt(v)) + ' s'
  const tokPerSec = (v: number) => fmt(v) + ' tok/s'

  // the near-black label reads on the light grey "Other" block; white on the rest
  const ink = (key: PhaseKey) => (key === 'other' ? 'var(--ph-other-ink)' : '#fff')

  function splitOf(phases: Record<PhaseKey, number>) {
    return PHASES.map((p) => ({ name: p.name, value: phases[p.key], color: p.color, ink: ink(p.key) }))
  }

  const allPhases = $derived.by(() => {
    const sum: Record<PhaseKey, number> = { load: 0, prompt: 0, write: 0, other: 0 }
    for (const t of turns) for (const p of PHASES) sum[p.key] += t.phases[p.key]
    return sum
  })

  const speedColumns = $derived(
    charted.map((t, i) => ({ label: `Turn ${firstCharted + i}`, values: [t.decode_tps] })),
  )
  const phaseColumns = $derived(
    charted.map((t, i) => ({
      label: `Turn ${firstCharted + i}`,
      values: PHASES.map((p) => t.phases[p.key]),
    })),
  )
  const speedPeak = $derived(Math.max(0, ...charted.map((t) => t.decode_tps)))
  const longest = $derived(Math.max(0, ...charted.map((t) => t.total_s)))

  const promptTokens = $derived(turns.reduce((s, t) => s + t.prompt_tokens, 0))
  const cachedTokens = $derived(turns.reduce((s, t) => s + t.cached_tokens, 0))
  const firstToken = (t: ProfiledTurn) => t.load_s + t.prefill_s
  const tableTurns = $derived(turns.slice(-TABLE_TURNS).toReversed())
  // a column for speculative decoding, when one of the turns had it
  const anyDrafted = $derived(tableTurns.some((t) => t.draft_tokens))
  const shownName = (t: ProfiledTurn) => (t.model ? modelName(t.model) : '-')
</script>

<div class="legend" style="margin-bottom:14px">
  {#each PHASES as p (p.key)}
    <span title={p.help}><i style:background={p.color}></i>{p.name}</span>
  {/each}
</div>

{#if !last}
  <div class="card">
    <p class="sub" style="margin:0">
      No turns yet: write something in the chat and each turn's timing shows up here.
    </p>
  </div>
{:else}
  <div class="tiles">
    <div class="card tile">
      <span>Writing speed</span><strong>{fmt(last.decode_tps)} <small>tok/s</small></strong>
      <small>last turn · {fmt(last.overallTps)} tok/s over the whole turn</small>
    </div>
    <div class="card tile">
      <span>Total time</span><strong>{seconds(last.total_s)}</strong>
      <small>{nf(last.prompt_tokens)} tokens in, {nf(last.completion_tokens)} out</small>
    </div>
    <div class="card tile">
      <span>First token after</span><strong>{seconds(firstToken(last))}</strong>
      <small>{fmt(last.prefill_tps)} tok/s reading the prompt</small>
    </div>
    <div class="card tile">
      <span>Prompt cache reuse</span><strong>{Math.round(100 * (cachedTokens / (promptTokens || 1)))}%</strong>
      <small>{nf(cachedTokens)} of {nf(promptTokens)} prompt tokens, all turns</small>
    </div>
  </div>

  <div class="card share">
    <div class="share__head">
      <h2 class="h2">Last turn</h2>
      <span class="muted"
        >{shownName(last)} · {runnerInfo(last.runner).name} · {seconds(last.total_s)}</span
      >
    </div>
    <SplitBar parts={splitOf(last.phases)} format={seconds} label="Where the last turn's time went" />
    <div class="share__head" style="margin-top:16px">
      <h2 class="h2">All {turns.length} turns</h2>
      <span class="muted">{seconds(PHASES.reduce((s, p) => s + allPhases[p.key], 0))}</span>
    </div>
    <SplitBar parts={splitOf(allPhases)} format={seconds} label="Where the time of all turns went" />
  </div>

  <div class="charts">
    <div class="card chart">
      <div class="chart__title">Writing speed per turn (tok/s)</div>
      <Columns
        columns={speedColumns}
        series={[{ name: 'writing speed', color: 'var(--accent)' }]}
        format={tokPerSec}
        label="Writing speed per turn"
      />
      <div class="chart__foot">
        <span>last {charted.length} turns</span><span>peak {fmt(speedPeak)}</span>
      </div>
    </div>
    <div class="card chart">
      <div class="chart__title">Time per turn by phase (s)</div>
      <Columns
        columns={phaseColumns}
        series={PHASES.map((p) => ({ name: p.name, color: p.color }))}
        format={seconds}
        label="Time per turn, split by phase"
      />
      <div class="chart__foot">
        <span>last {charted.length} turns</span><span>longest {seconds(longest)}</span>
      </div>
    </div>
  </div>

  <div class="card">
    <h2 class="h2" style="margin-bottom:6px">Recent turns by phase</h2>
    <div class="tablewrap">
      <table class="table">
        <thead>
          <tr>
            <th>Turn</th>
            <th>Model</th>
            <th>Runner</th>
            {#each PHASES as p (p.key)}
              <th class="num"><i class="sw" style:background={p.color}></i>{p.name}</th>
            {/each}
            <th class="num">Total</th>
            <th class="num">Write tok/s</th>
            {#if anyDrafted}<th class="num" title="Drafted tokens the model kept">Drafted kept</th>{/if}
          </tr>
        </thead>
        <tbody>
          {#each tableTurns as t, i (t.at)}
            <tr>
              <td>{turns.length - i}</td>
              <td>{shownName(t)}</td>
              <td>{runnerInfo(t.runner).name}</td>
              {#each PHASES as p (p.key)}
                <td class="num">{seconds(t.phases[p.key])}</td>
              {/each}
              <td class="num">{seconds(t.total_s)}</td>
              <td class="num">{fmt(t.decode_tps)}</td>
              {#if anyDrafted}
                <td class="num">{t.draft_tokens ? `${nf(t.draft_accepted ?? 0)} of ${nf(t.draft_tokens)}` : '-'}</td>
              {/if}
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  </div>
{/if}

<style>
  .legend {
    display: flex;
    gap: 14px;
    flex-wrap: wrap;
    margin: 0;
    font-size: 12px;
    line-height: 1.6;
    color: var(--ink-muted);
  }
  .legend span {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }
  .legend i {
    width: 9px;
    height: 9px;
    border-radius: 3px;
  }
  .tiles {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: 14px;
  }
  .tile {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .tile span {
    font-size: 12px;
    color: var(--ink-muted);
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .tile strong {
    font-size: 28px;
    font-weight: 900;
    font-variant-numeric: tabular-nums;
    line-height: 1.1;
  }
  .tile small {
    font-size: 12px;
    color: var(--ink-muted);
  }
  .share {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .share__head {
    display: flex;
    justify-content: space-between;
    font-size: 13px;
  }
  .charts {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 14px;
  }
  /* Columns.svelte's chart */
  .chart :global(svg) {
    display: block;
    width: 100%;
    height: 130px;
  }
  .chart__title {
    font-size: 13px;
    font-weight: 700;
    margin-bottom: 10px;
  }
  .table i.sw {
    display: inline-block;
    width: 8px;
    height: 8px;
    border-radius: 2px;
    margin-right: 6px;
  }
  @media (max-width: 1100px) {
    .tiles {
      grid-template-columns: repeat(2, minmax(0, 1fr));
    }
    .charts {
      grid-template-columns: 1fr;
    }
  }
</style>
