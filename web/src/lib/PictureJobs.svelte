<script lang="ts">
  // Pictures made in the background for the open chat, above the message box: those ComfyUI is
  // making, and those done whose look waits for the reply being written.
  import { store } from './convs.svelte'
  import Icon from './Icon.svelte'
  import { jobsIn, type Job } from './jobs.svelte'
  import { openStep } from './reveal'
  import { scrollToMessage } from './thread-window.svelte'
  import { skipLook } from './turns-api'

  const making = $derived(jobsIn(store.cur?.id).filter((j) => !j.landed))
  const ready = $derived(jobsIn(store.cur?.id).filter((j) => j.landed && j.look))
  let now = $state(Date.now())
  $effect(() => {
    if (!making.length) return
    now = Date.now()
    const tick = setInterval(() => (now = Date.now()), 1000)
    return () => clearInterval(tick)
  })
  const makingFor = $derived.by(() => {
    const started = making.map((j) => j.step.started ?? now)
    return started.length ? Math.max(0, Math.round((now - Math.min(...started)) / 1000)) : 0
  })
  const toStep = (job: Job) => void scrollToMessage(job.reply, () => openStep(job.reply, job.at))
</script>

{#if making.length || ready.length}
  <div class="jobs" role="status">
    {#if making.length}
      <button class="jobline" title="Go to it" onclick={() => toStep(making[0]!)}>
        <span class="jobdot"></span>
        {making.length === 1 ? '1 picture' : `${making.length} pictures`} in the making · {makingFor} s
      </button>
    {/if}
    {#each ready as job (job.job)}
      <span class="jobline jobline--ready">
        <Icon name="check" size="xs" />Picture ready · Nektar looks at it after this reply
      </span>
      <button class="sbtn" onclick={() => void skipLook(job.job).catch(() => {})}>Skip the look</button>
    {/each}
  </div>
{/if}

<style>
  .jobs {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    max-width: 930px;
    margin: 0 auto 8px;
    font-size: 12.5px;
    color: var(--ink-muted);
  }
  .jobline {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    padding: 4px 11px;
    border: 1px solid var(--line);
    border-radius: 999px;
    background: var(--surface);
    color: inherit;
    font: inherit;
    font-variant-numeric: tabular-nums;
  }
  button.jobline {
    cursor: pointer;
  }
  button.jobline:hover {
    color: var(--ink);
  }
  .jobdot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--accent);
    animation: making 1.2s ease-in-out infinite;
  }
  @keyframes making {
    50% {
      opacity: 0.35;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .jobdot {
      animation: none;
    }
  }
</style>
