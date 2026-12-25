<script lang="ts">
  // Pictures the model made with a skill's ComfyUI workflow: a line that says where the job is,
  // opening to the slots it set, and while ComfyUI works, its newest preview of the picture. The
  // pictures themselves are with the reply's files. Made in the background, the line says so, its
  // job keeps it up to date after the reply is written, and it has its own Stop. One the model
  // waited for, when it could have been made in the background, says that.
  import type { ImageStep } from './convs.svelte'
  import Icon from './Icon.svelte'
  import { jobFor } from './jobs.svelte'
  import { stopJob } from './turns-api'

  let {
    step,
    reply,
    at,
    live: writing,
    preview: fromTurn,
  }: {
    step: ImageStep
    /** the reply's id, and the step's place in it */
    reply: string
    at: number
    /** the reply is being written */
    live: boolean
    preview?: string
  } = $props()

  const job = $derived(step.background ? jobFor(reply, at) : undefined)
  const live = $derived(writing || (!!job && !job.landed))
  const preview = $derived(fromTurn ?? job?.preview)
  let stopping = $state(false)

  function stopIt(e: MouseEvent) {
    // (in the summary: not a click that opens it)
    e.preventDefault()
    if (!job || stopping) return
    stopping = true
    void stopJob(job.job).catch(() => (stopping = false))
  }

  const working = $derived(step.state === 'run' || step.state === 'queued' || step.state === 'running')

  // the time so far, while ComfyUI has the job and the reply is being written
  let now = $state(Date.now())
  $effect(() => {
    if (!live || !working || step.started === undefined) return
    now = Date.now()
    const tick = setInterval(() => (now = Date.now()), 1000)
    return () => clearInterval(tick)
  })
  const sofar = $derived(step.started === undefined ? 0 : Math.max(0, Math.round((now - step.started) / 1000)))

  const steps = $derived(step.progress ? `step ${step.progress[0]} of ${step.progress[1]}` : '')
  const count = $derived(step.pictures?.length ?? 0)
  const made = $derived(count === 1 ? 'a picture' : `${count} pictures`)
  const verb = $derived(
    step.state === 'ok'
      ? `Made ${made}`
      : step.state === 'err'
        ? "Couldn't make a picture"
        : step.state === 'stopped'
          ? 'Stopped making a picture'
          : 'Makes a picture',
  )
  const ending = $derived(
    step.state === 'queued'
      ? step.ahead
        ? `queued, ${step.ahead} ahead`
        : 'queued'
      : step.state === 'running'
        ? [step.node ?? 'generating', steps, `${sofar} s`].filter(Boolean).join(' · ')
        : step.state === 'ok'
          ? `${step.seconds ?? 0} s`
          : step.state === 'err'
            ? 'failed'
            : '',
  )
  const slots = $derived(Object.entries(step.slots ?? {}))
  /** A slot's value as text: a LoRA list (`{"name": 0.6}`) as its names and strengths. */
  function shown(value: unknown): string {
    if (typeof value === 'string') return value
    if (value && typeof value === 'object' && !Array.isArray(value)) {
      const entries = Object.entries(value)
      return entries.length ? entries.map(([name, v]) => `${name} ${String(v)}`).join('\n') : 'none'
    }
    return JSON.stringify(value)
  }
</script>

<div class="img is-{step.state}" id="step-{reply}-{at}">
<details>
  <summary>
    <Icon name="image" size="sm" />
    <span>{verb} with <b>{step.file}</b> from {step.skill}</span>
    {#if working && live}
      <span class="dots"><i></i><i></i><i></i></span>
    {/if}
    {#if step.background && working}
      <span class="later" title="ComfyUI makes it while the chat goes on"
        ><Icon name="timer" size="xs" />in the background</span
      >
    {/if}
    {#if step.waited}
      <span class="waited" title="The model waited for it in its reply, rather than in the background"
        >waited</span
      >
    {/if}
    <small>{ending}</small>
    {#if job && working && live}
      <button class="stopjob" onclick={stopIt} disabled={stopping} aria-label="Stop this picture"
        >{stopping ? 'Stopping' : 'Stop'}</button
      >
    {/if}
    <!-- the bar first: the chevron stays the line's last child -->
    {#if step.state === 'running' && step.progress && live}
      <span
        class="bar"
        role="progressbar"
        aria-label="Steps of {step.node ?? 'the picture'}"
        aria-valuemin={0}
        aria-valuemax={step.progress[1]}
        aria-valuenow={step.progress[0]}
        ><span style:width="{(100 * step.progress[0]) / Math.max(1, step.progress[1])}%"></span></span
      >
    {/if}
    <Icon name="chev" size="sm" />
  </summary>
  <div class="img__body">
    {#if step.err}
      <p class="why">{step.err}</p>
    {/if}
    {#if slots.length}
      <dl class="slots">
        {#each slots as [name, value] (name)}
          <dt>{name}</dt>
          <dd>{shown(value)}</dd>
        {/each}
      </dl>
    {:else}
      <p class="quiet">No slots set: the workflow's own values.</p>
    {/if}
  </div>
</details>
  <!-- outside the details: shown while they're closed -->
  {#if preview && live && step.state === 'running'}
    <img class="preview" src={preview} alt="Preview so far" />
  {/if}
</div>

<style>
  .img {
    min-width: 0;
    max-width: 100%;
    border: 1px solid var(--line);
    border-radius: 12px;
    background: var(--surface);
  }
  .img.is-err {
    border-color: color-mix(in srgb, var(--del) 45%, var(--line));
  }
  .img > details > summary {
    position: relative;
    list-style: none;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 9px 13px;
    cursor: pointer;
    user-select: none;
    -webkit-user-select: none;
    font-size: 13px;
    color: var(--ink-muted);
  }
  .img > details > summary::-webkit-details-marker {
    display: none;
  }
  .img > details > summary:hover {
    color: var(--ink);
  }
  /* the steps done, along the line's foot */
  .bar {
    position: absolute;
    left: 13px;
    right: 13px;
    bottom: 0;
    height: 2px;
    border-radius: 1px;
    background: var(--line-soft);
    overflow: hidden;
  }
  .bar > span {
    display: block;
    height: 100%;
    background: var(--accent);
    transition: width 0.3s ease;
  }
  @media (prefers-reduced-motion: reduce) {
    .bar > span {
      transition: none;
    }
  }
  .img b {
    color: var(--ink-soft);
    font-weight: 600;
  }
  .later {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 1px 8px;
    border: 1px solid color-mix(in srgb, var(--accent) 55%, transparent);
    border-radius: 999px;
    color: var(--accent-text);
    font-size: 11px;
    white-space: nowrap;
  }
  .waited {
    padding: 1px 8px;
    border: 1px solid var(--line);
    border-radius: 999px;
    color: var(--ink-muted);
    font-size: 11px;
    white-space: nowrap;
  }
  .stopjob {
    padding: 1px 8px;
    border: 1px solid var(--line);
    border-radius: 6px;
    background: none;
    color: var(--ink-muted);
    font: inherit;
    font-size: 11.5px;
    cursor: pointer;
  }
  .stopjob:hover:not(:disabled) {
    color: var(--ink);
    border-color: var(--ink-muted);
  }
  .img small {
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
  }
  .img.is-err > details > summary small {
    color: var(--del);
    font-weight: 600;
  }
  /* the chevron, at the end: right while closed, down when open */
  .img > details > summary > :global(.ic:last-child) {
    margin-left: auto;
    transform: rotate(-90deg);
    transition: transform 0.2s ease;
  }
  .img > details[open] > summary > :global(.ic:last-child) {
    transform: none;
  }
  @media (prefers-reduced-motion: reduce) {
    .img > details > summary > :global(.ic:last-child) {
      transition: none;
    }
  }
  /* the newest preview, the size the finished picture is shown at */
  .preview {
    display: block;
    max-width: min(320px, calc(100% - 26px));
    max-height: 240px;
    margin: 10px 13px 11px;
    border-radius: 10px;
    border: 1px solid var(--line);
  }
  .img__body {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 0 13px 11px;
  }
  .slots {
    display: grid;
    grid-template-columns: max-content minmax(0, 1fr);
    gap: 4px 12px;
    margin: 0;
    font-size: 12.5px;
  }
  .slots dt {
    color: var(--ink-muted);
    font-family: var(--mono);
  }
  .slots dd {
    margin: 0;
    color: var(--ink-soft);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .why {
    margin: 0;
    font-size: 13px;
    color: var(--del);
    white-space: pre-wrap;
  }
  .quiet {
    margin: 0;
    font-size: 12.5px;
    color: var(--ink-muted);
  }
</style>
