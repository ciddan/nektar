<script lang="ts">
  // The Monitor's overview: what the runner of the model in use is doing now, the last finished
  // turn, the context and the machine, and the recent turns.
  import { chat, type Phase } from '../chat.svelte'
  import Trend from '../charts/Trend.svelte'
  import { modelName } from '../engine.svelte'
  import { runnerInfo } from '../runners'
  import { settings } from '../settings.svelte'
  import { fmt, GB, nf } from '../util'
  import MetricCard from './MetricCard.svelte'
  import { LIVE_SAMPLES, monitor } from './monitor.svelte'
  import type { ProfiledTurn } from './phases'

  const h = $derived(monitor.health)
  const sys = $derived(h?.system)
  /** the runner of the model in use, whose processes the numbers are */
  const runner = $derived(runnerInfo(h?.runner))
  const gpu = $derived(sys?.gpu_busy_pct != null ? sys : null)
  const shownModel = $derived(h?.model ?? settings.model)
  const sched = $derived(h?.scheduler)
  const turns = $derived(monitor.turns)
  const last = $derived(turns.at(-1))
  const recent = $derived(turns.slice(-40))
  const turnLabel = (t: ProfiledTurn) => `turn ${turns.indexOf(t) + 1}`
  const recentLabels = $derived(recent.map(turnLabel))

  // ---- now
  type Activity =
    | 'idle'
    | 'loading'
    | 'reading'
    | 'thinking'
    | 'writing'
    | 'searching'
    | 'running'
    | 'busy'
    | 'error'
  const BADGES: { key: Activity; text: string; tone: string }[] = [
    { key: 'idle', text: 'Idle', tone: '' },
    { key: 'loading', text: 'Loading', tone: '' },
    { key: 'reading', text: 'Reading', tone: 'badge--info' },
    { key: 'thinking', text: 'Thinking', tone: 'badge--violet' },
    { key: 'writing', text: 'Writing', tone: 'badge--accent' },
    { key: 'searching', text: 'Searching', tone: 'badge--violet' },
    { key: 'running', text: 'Running code', tone: 'badge--violet' },
    { key: 'error', text: 'Error', tone: '' },
  ]
  const FROM_PHASE: Record<Phase, Activity> = {
    idle: 'idle',
    stopped: 'idle',
    // ComfyUI has the GPU: the model is out of memory until it's done
    waiting: 'loading',
    loading: 'loading',
    reading: 'reading',
    thinking: 'thinking',
    writing: 'writing',
    searching: 'searching',
    running: 'running',
    // the model writes the summary of a conversation's earlier messages
    summarizing: 'writing',
    error: 'error',
  }
  // this page's own reply, else a request from another client that the runner is serving
  const activity = $derived<Activity>(
    chat.busy ? FROM_PHASE[chat.phase] : sched?.active ? 'busy' : FROM_PHASE[chat.phase],
  )
  const ACTIVITY_TEXT: Record<Activity, string> = {
    idle: 'Idle, waiting for a request',
    loading: 'Loading the model into memory',
    reading: 'Reading the prompt',
    thinking: 'Thinking',
    writing: 'Writing the reply',
    searching: 'Searching the web',
    running: 'Running code in the sandbox',
    busy: 'Serving another client',
    error: 'The last request ended with an error',
  }

  // the clock for the live numbers
  let now = $state(performance.now())
  $effect(() => {
    const timer = setInterval(() => (now = performance.now()), 250)
    return () => clearInterval(timer)
  })
  const writing = $derived(chat.busy && chat.tFirst > 0)
  const speedNow = $derived(monitor.liveTps.at(-1) ?? 0)
  const writeSecs = $derived(writing ? (now - chat.tFirst) / 1000 : 0)
  const speedAvg = $derived(writeSecs > 0.5 && chat.tokens > 1 ? (chat.tokens - 1) / writeSecs : 0)
  const livePeak = $derived(Math.max(0, ...monitor.liveTps))
  const liveLabels = $derived(
    monitor.liveTps.map((_, i) => {
      const ago = monitor.liveTps.length - 1 - i
      return ago ? `${ago} s ago` : 'now'
    }),
  )

  // ---- context and machine
  const ctx = $derived(h?.context_tokens || 1)
  const ctxUsed = $derived(last ? last.prompt_tokens + last.completion_tokens : 0)
  const ctxPct = $derived(Math.min(100, (100 * ctxUsed) / ctx))
  const GAUGE_ARC = 292 // the visible three quarters of the circle's 390 length
  // FLM's own prefix cache details; llama.cpp's turns have only the cached token count
  const cache = $derived(
    last?.runner === 'llama.cpp'
      ? null
      : (last?.prefix_cache as Record<string, unknown> | null | undefined),
  )
  const drafted = (t: ProfiledTurn) => t.draft_tokens ?? 0
  const keptShare = (t: ProfiledTurn) => (drafted(t) ? (t.draft_accepted ?? 0) / drafted(t) : 0)
  const drafting = $derived(!!last && drafted(last) > 0)
  const num = (v: unknown) => (typeof v === 'number' && Number.isFinite(v) ? v : null)
  const gb = (bytes: number) => fmt(bytes / GB, 2)
  /** What the prompt reading took: the tokens read, not those the cache already held. */
  function promptRead(t: ProfiledTurn): string {
    const read = `${nf(t.prompt_tokens - t.cached_tokens)} tokens in ${fmt(t.prefill_s, 2)} s`
    return t.cached_tokens ? `${read}, ${nf(t.cached_tokens)} from the cache` : read
  }
</script>

<div class="card">
  <div class="state__head">
    <h2 class="h2">Model state</h2>
    <div class="state__badges">
      {#each BADGES as b (b.key)}
        <span class="badge {b.tone}" data-active={String(activity === b.key || (activity === 'busy' && b.key === 'writing'))}
          >{b.text}</span
        >
      {/each}
    </div>
    <span class="spacer"></span>
    <span class="sub model-in-use" style="margin:0"
      >{shownModel ? modelName(shownModel) : 'No model'}{#if h}<span class="badge">{runner.name}</span>{/if}</span
    >
  </div>
  <div class="state__row">
    <strong>{ACTIVITY_TEXT[activity]}</strong>
    {#if sched}
      <span class="muted"
        >{sched.active} active of {sched.capacity} · {nf(sched.completed)} done · {sched.cancelled} stopped · {sched.failed}
        failed</span
      >
    {/if}
  </div>
  <div class="livegrid" style:--cards={gpu ? 7 : 6}>
    <div class="livenum">
      <span>Speed now</span><b>{writing ? fmt(speedNow) : '-'}</b>
      <small>{writing ? `tok/s · average ${fmt(speedAvg)}` : chat.phase === 'loading' ? 'loading the model' : chat.busy ? 'reading the prompt' : 'idle'}</small>
    </div>
    <div class="livenum">
      <span>Tokens written</span><b>{chat.busy && chat.tokens ? nf(chat.tokens) : '-'}</b>
      <small>{writing ? `in ${fmt(writeSecs)} s` : ''}</small>
    </div>
    <div class="livenum">
      <span>Prompt</span>
      {#if chat.busy && !writing}
        <b>{fmt((now - chat.t0) / 1000)} s</b><small>reading it</small>
      {:else}
        <b>{last ? nf(last.prompt_tokens) : '-'}</b><small>tokens, last turn</small>
      {/if}
    </div>
    <div class="livenum">
      <span>Prompt cache</span><b>{last ? Math.round(100 * last.cacheShare) + '%' : '-'}</b>
      <small
        >{last
          ? `${nf(last.cached_tokens)} of ${nf(last.prompt_tokens)} tokens reused`
          : 'reused from earlier turns'}</small
      >
    </div>
    <div class="livenum" title={runner.offloaded}>
      <span>{runner.process ?? 'Runner'} CPU</span>
      <b>{sys?.engine_cpu_pct != null && sys.cores ? Math.round(sys.engine_cpu_pct / sys.cores) + '%' : '-'}</b>
      <small>{sys?.engine_cpu_pct != null ? `${fmt(sys.engine_cpu_pct / 100)} of ${sys.cores} cores` : ''}</small>
    </div>
    <div class="livenum">
      <span>{runner.process ?? 'Runner'} RAM</span><b
        >{sys && runner.process ? fmt(sys.engine_rss_gb) + ' GB' : '-'}</b
      >
      <small
        >{!runner.process
          ? 'it runs on another machine'
          : gpu && h?.runner === 'llama.cpp'
            ? "its model's weights are in GPU memory"
            : sys
            ? `${fmt(sys.ram_avail_gb)} of ${fmt(sys.ram_total_gb)} GB free`
            : ''}</small
      >
    </div>
    {#if gpu}
      <div
        class="livenum"
        title="The GPU, where llama.cpp runs models. FastFlowLM's work is on the NPU, which reports nothing."
      >
        <span>GPU</span><b>{Math.round(gpu.gpu_busy_pct ?? 0)}%</b>
        <small>{fmt(gpu.gpu_mem_gb ?? 0)} GB of memory in use</small>
      </div>
    {/if}
  </div>
  <div class="livechart">
    <Trend
      values={monitor.liveTps}
      labels={liveLabels}
      format={(v) => fmt(v) + ' tok/s'}
      name="writing speed"
      variant="area"
      height={64}
      slots={LIVE_SAMPLES}
    />
  </div>
  <div class="chart__foot">
    <span>Writing speed (tok/s), last 2 minutes, replies from this page</span><span
      >{livePeak > 0 ? `peak ${fmt(livePeak)}` : ''}</span
    >
  </div>
</div>

<h2 class="h2 monsec">Last finished turn</h2>
{#if last}
  <div class="metrics" style:--cards={drafting ? 5 : 4}>
    <MetricCard
      label="Writing speed"
      icon="gauge"
      value={fmt(last.decode_tps)}
      unit="tok/s"
      sub="{runnerInfo(last.runner).name}'s decoding speed"
      trend={recent.map((t) => t.decode_tps)}
      trendLabels={recentLabels}
      format={(v) => fmt(v) + ' tok/s'}
    />
    <MetricCard
      label="Prompt reading"
      icon="file"
      value={fmt(last.prefill_tps)}
      unit="tok/s"
      sub={promptRead(last)}
      trend={recent.map((t) => t.prefill_tps)}
      trendLabels={recentLabels}
      format={(v) => fmt(v) + ' tok/s'}
    />
    <MetricCard
      label="First token after"
      icon="timer"
      value={fmt(last.prefill_s + last.load_s, 2)}
      unit="s"
      sub={last.load_s >= 0.5 ? `${fmt(last.load_s)} s of it loading the model` : 'the model was already loaded'}
      trend={recent.map((t) => t.prefill_s + t.load_s)}
      trendLabels={recentLabels}
      format={(v) => fmt(v, 2) + ' s'}
    />
    <MetricCard
      label="Duration"
      icon="timer"
      value={fmt(last.total_s)}
      unit="s"
      sub="{nf(last.completion_tokens)} tokens written · {fmt(last.overallTps)} tok/s overall"
      trend={recent.map((t) => t.total_s)}
      trendLabels={recentLabels}
      format={(v) => fmt(v) + ' s'}
    />
    {#if drafting}
      <MetricCard
        label="Drafted"
        icon="bulb"
        value={String(Math.round(100 * keptShare(last)))}
        unit="% kept"
        sub="{nf(last.draft_accepted ?? 0)} of {nf(drafted(last))} drafted tokens kept"
        trend={recent.filter((t) => drafted(t)).map((t) => 100 * keptShare(t))}
        trendLabels={recent.filter((t) => drafted(t)).map(turnLabel)}
        format={(v) => Math.round(v) + '% kept'}
      />
    {/if}
  </div>
{:else}
  <div class="card">
    <p class="sub" style="margin:0">No turns yet: write something in the chat and the numbers appear here.</p>
  </div>
{/if}

<div class="row2">
  <div class="card">
    <h2 class="h2">Context of the last turn</h2>
    <div class="gauge">
      <svg viewBox="0 0 150 150" aria-hidden="true">
        <circle cx="75" cy="75" r="62" fill="none" stroke="var(--surface-2)" stroke-width="13" stroke-linecap="round" stroke-dasharray="{GAUGE_ARC} 390" />
        <circle
          cx="75"
          cy="75"
          r="62"
          fill="none"
          stroke="var(--accent)"
          stroke-width="13"
          stroke-linecap="round"
          stroke-dasharray="{((GAUGE_ARC * ctxPct) / 100).toFixed(1)} 390"
        />
      </svg>
      <div class="gauge__read">
        <b>{ctxPct < 10 ? fmt(ctxPct) : Math.round(ctxPct)}%</b>
        <span class="sub" style="margin:0">{fmt(ctxUsed / 1000)}k of {Math.round(ctx / 1000)}k</span>
      </div>
    </div>
  </div>
  <div class="card">
    <h2 class="h2">Machine and cache</h2>
    {#if sys}
      {#if runner.process}
        <div class="barread">
          <span>{runner.process} RAM</span><span class="muted">{fmt(sys.engine_rss_gb)} GB</span>
        </div>
        <div class="progress" data-tone="violet">
          <i style:width="{(100 * sys.engine_rss_gb) / sys.ram_total_gb}%"></i>
        </div>
      {/if}
      <div class="barread">
        <span>Machine RAM in use</span><span class="muted"
          >{fmt(sys.ram_total_gb - sys.ram_avail_gb)} of {fmt(sys.ram_total_gb)} GB</span
        >
      </div>
      <div class="progress" data-tone="sun">
        <i style:width="{(100 * (sys.ram_total_gb - sys.ram_avail_gb)) / sys.ram_total_gb}%"></i>
      </div>
      {#if sys.engine_cpu_pct != null && sys.cores}
        <div class="barread">
          <span>{runner.process} CPU</span><span class="muted"
            >{fmt(sys.engine_cpu_pct / 100)} of {sys.cores} cores</span
          >
        </div>
        <div class="progress" data-tone="info">
          <i style:width="{Math.min(100, sys.engine_cpu_pct / sys.cores)}%"></i>
        </div>
      {/if}
      {#if gpu?.gpu_mem_total_gb}
        <div class="barread">
          <span>GPU memory</span><span class="muted"
            >{fmt(gpu.gpu_mem_gb ?? 0)} of {fmt(gpu.gpu_mem_total_gb)} GB {gpu.gpu_own_memory
              ? 'of its own'
              : 'it can map'}</span
          >
        </div>
        <div class="progress" data-tone="info">
          <i style:width="{(100 * (gpu.gpu_mem_gb ?? 0)) / gpu.gpu_mem_total_gb}%"></i>
        </div>
      {/if}
    {/if}
    {#if cache && num(cache.bytes_budget)}
      <div class="barread">
        <span>Prefix cache</span><span class="muted"
          >{gb(num(cache.bytes_used) ?? 0)} of {gb(num(cache.bytes_budget)!)} GB · {num(cache.slots_used) ?? 0} of {num(
            cache.slots_max,
          ) ?? 0} slots</span
        >
      </div>
      <div class="progress"><i style:width="{(100 * (num(cache.bytes_used) ?? 0)) / num(cache.bytes_budget)!}%"></i></div>
      <div class="barread">
        <span>Last lookup</span><span class="muted"
          >{String(cache.lookup ?? '-')}{cache.miss_reason ? ` · ${String(cache.miss_reason)}` : ''}</span
        >
      </div>
    {/if}
    <div class="barread"><span>Turns recorded</span><span class="muted">{turns.length}</span></div>
  </div>
</div>

<div class="card">
  <div class="row" style="margin-bottom:6px"><h2 class="h2">Recent turns</h2></div>
  <div class="tablewrap">
    <table class="table">
      <thead>
        <tr>
          <th>Turn</th>
          <th>Model</th>
          <th>Runner</th>
          <th class="num">Prompt</th>
          <th class="num">Cached</th>
          <th class="num">Output</th>
          <th class="num">Prompt tok/s</th>
          <th class="num">Write tok/s</th>
          <th class="num">First token</th>
          <th class="num">Total</th>
        </tr>
      </thead>
      <tbody>
        {#each turns.slice(-10).toReversed() as t (t.at)}
          <tr>
            <td>{turns.indexOf(t) + 1}</td>
            <td>{t.model ? modelName(t.model) : '-'}</td>
            <td>{runnerInfo(t.runner).name}</td>
            <td class="num">{nf(t.prompt_tokens)}</td>
            <td class="num">{nf(t.cached_tokens)}</td>
            <td class="num">{nf(t.completion_tokens)}</td>
            <td class="num">{fmt(t.prefill_tps)}</td>
            <td class="num">{fmt(t.decode_tps)}</td>
            <td class="num">{fmt(t.prefill_s + t.load_s, 2)} s</td>
            <td class="num">{fmt(t.total_s)} s</td>
          </tr>
        {:else}
          <tr><td colspan="10" class="muted">No turns yet.</td></tr>
        {/each}
      </tbody>
    </table>
  </div>
</div>

<style>
  .state__head {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 12px 18px;
  }
  .model-in-use {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .state__badges {
    display: flex;
    flex-wrap: wrap;
    gap: 7px;
  }
  .state__badges .badge {
    opacity: 0.38;
  }
  .state__badges .badge[data-active='true'] {
    opacity: 1;
  }
  .state__row {
    display: flex;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 6px 18px;
    margin: 16px 0 10px;
    font-size: 13px;
  }
  .livegrid {
    display: grid;
    grid-template-columns: repeat(var(--cards, 6), minmax(0, 1fr));
    gap: 10px;
    margin-top: 4px;
  }
  .livenum {
    display: flex;
    flex-direction: column;
    gap: 3px;
    padding: 10px 12px;
    border: 1px solid var(--line-soft);
    border-radius: 12px;
    background: var(--surface-2);
    min-width: 0;
  }
  .livenum span {
    font-size: 11.5px;
    font-weight: 600;
    color: var(--ink-muted);
  }
  .livenum b {
    font-size: 22px;
    font-weight: 900;
    line-height: 1.1;
    font-variant-numeric: tabular-nums;
  }
  .livenum small {
    font-size: 11px;
    color: var(--ink-muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .livechart {
    display: block;
    width: 100%;
    height: 64px;
    margin-top: 14px;
  }
  .monsec {
    margin: 6px 0 -4px;
  }
  .metrics {
    display: grid;
    grid-template-columns: repeat(var(--cards, 4), minmax(0, 1fr));
    gap: 14px;
  }
  .row2 {
    display: grid;
    grid-template-columns: minmax(250px, 1fr) minmax(0, 2.4fr);
    gap: 14px;
  }
  .gauge {
    position: relative;
    width: 140px;
    height: 140px;
    margin: 8px auto 12px;
  }
  .gauge svg {
    width: 140px;
    height: 140px;
    transform: rotate(135deg);
  }
  .gauge__read {
    position: absolute;
    inset: 0;
    display: grid;
    place-content: center;
    text-align: center;
  }
  .gauge__read b {
    font-size: 26px;
    font-weight: 900;
  }
  .barread {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    font-size: 12px;
    margin: 10px 0 6px;
  }
  .barread span:first-child {
    font-weight: 700;
  }
  .progress {
    height: 8px;
    border-radius: 999px;
    background: var(--surface-2);
    border: 1px solid var(--line-soft);
    overflow: hidden;
  }
  .progress > i {
    display: block;
    height: 100%;
    border-radius: inherit;
    background: var(--accent);
    transition: width 0.6s var(--ease);
  }
  .progress[data-tone='info'] > i {
    background: var(--info);
  }
  .progress[data-tone='violet'] > i {
    background: var(--violet);
  }
  .progress[data-tone='sun'] > i {
    background: #f5a524;
  }
  @media (max-width: 1100px) {
    .metrics {
      grid-template-columns: repeat(2, minmax(0, 1fr));
    }
    .row2 {
      grid-template-columns: 1fr;
    }
    .livegrid {
      grid-template-columns: repeat(3, minmax(0, 1fr));
    }
  }
  @media (max-width: 620px) {
    .livegrid {
      grid-template-columns: repeat(2, minmax(0, 1fr));
    }
  }
</style>
