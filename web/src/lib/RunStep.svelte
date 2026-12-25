<script lang="ts">
  // Code the model ran in the sandbox: a line that says what it was and how it ended ("Ran
  // TypeScript with Deno"), opening to the code and what it printed. Red when the code failed or
  // couldn't run.
  import CodeBlock from './CodeBlock.svelte'
  import type { RunStep } from './convs.svelte'
  import Icon from './Icon.svelte'
  import { runLanguage } from './run-language'

  let { step }: { step: RunStep } = $props()

  const language = $derived(runLanguage(step))
  const ending = $derived(
    step.state === 'run'
      ? ''
      : step.state === 'stopped'
        ? 'stopped'
        : step.err
        ? "couldn't run"
        : step.timedOut
          ? 'out of time'
          : `exit ${step.exit ?? '?'}`,
  )
  /** why a failed run failed, in a line, beside how it ended: the sandbox's reason, or the last
   * line of what the code wrote to its errors */
  const why = $derived.by(() => {
    if (step.state !== 'err') return ''
    if (step.err) return step.err
    const lines = (step.stderr ?? '').split('\n').filter((line) => line.trim())
    return lines.at(-1)?.trim() ?? ''
  })
</script>

<details class="run is-{step.state}">
  <summary>
    <Icon name="term" size="sm" />
    <span>
      {step.state === 'run' ? 'Runs' : 'Ran'} <b>{language.what}</b>{language.runtime
        ? ` with ${language.runtime}`
        : ''}
    </span>
    {#if step.state === 'run'}
      <span class="dots"><i></i><i></i><i></i></span>
    {:else}
      <small>{ending}</small>
    {/if}
    {#if step.files?.length}
      <small class="files">{step.files.length} {step.files.length === 1 ? 'file' : 'files'}</small>
    {/if}
    {#if why}
      <span class="why-line" title={why}>{why}</span>
    {/if}
    <Icon name="chev" size="sm" />
  </summary>
  <div class="run__body">
    <CodeBlock code={step.code} lang={language.lang} />
    {#if step.err}
      <p class="why">{step.err}</p>
    {/if}
    {#if step.stdout}
      <CodeBlock code={step.stdout} lang="output" />
    {/if}
    {#if step.stderr}
      <div class="errors"><CodeBlock code={step.stderr} lang="errors" /></div>
    {/if}
    {#if step.state === 'stopped'}
      <p class="quiet">You stopped it before it ended.</p>
    {:else if step.state !== 'run' && !step.err && !step.stdout && !step.stderr}
      <p class="quiet">It printed nothing.</p>
    {/if}
    {#each step.notes ?? [] as note, i (i)}
      <p class="quiet">{note}</p>
    {/each}
  </div>
</details>

<style>
  .run {
    min-width: 0;
    max-width: 100%;
    border: 1px solid var(--line);
    border-radius: 12px;
    background: var(--surface);
  }
  .run.is-err {
    border-color: color-mix(in srgb, var(--del) 45%, var(--line));
  }
  .run > summary {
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
  .run > summary::-webkit-details-marker {
    display: none;
  }
  .run > summary:hover {
    color: var(--ink);
  }
  .run b {
    color: var(--ink-soft);
    font-weight: 600;
  }
  .run small {
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
  }
  .run.is-err > summary small:not(.files) {
    color: var(--del);
    font-weight: 600;
  }
  /* the reason, in a line that gives way to the rest of the summary */
  .why-line {
    flex: 1 1 0;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-family: var(--mono);
    font-size: 11.5px;
    color: color-mix(in srgb, var(--del) 75%, var(--ink-muted));
  }
  .files::before {
    content: '· ';
  }
  /* the chevron, at the end: right while closed, down when open */
  .run > summary > :global(.ic:last-child) {
    margin-left: auto;
    transform: rotate(-90deg);
    transition: transform 0.2s ease;
  }
  .run[open] > summary > :global(.ic:last-child) {
    transform: none;
  }
  @media (prefers-reduced-motion: reduce) {
    .run > summary > :global(.ic:last-child) {
      transition: none;
    }
  }
  .run__body {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 0 10px 10px;
  }
  .errors :global(.codeblock) {
    border-color: color-mix(in srgb, var(--del) 45%, var(--line-soft));
  }
  .errors :global(.codehead span) {
    color: #f19a9a;
  }
  .why {
    margin: 0;
    font-size: 13px;
    color: var(--del);
  }
  .quiet {
    margin: 0;
    font-size: 12.5px;
    color: var(--ink-muted);
  }
</style>
