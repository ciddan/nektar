<script lang="ts">
  // Code the model ran in the sandbox: a line that says what it was and how it ended ("Ran
  // TypeScript with Deno"), opening to the code and what it printed. Red when the code failed or
  // couldn't run.
  import CodeBlock from './CodeBlock.svelte'
  import type { RunStep } from './server-types'
  import { runLanguage } from './run-language'
  import StepDetails from './StepDetails.svelte'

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

<StepDetails kind="run" state={step.state} icon="term" going={step.state === 'run'} code>
  {#snippet said()}
    {step.state === 'run' ? 'Runs' : 'Ran'} <b>{language.what}</b>{language.runtime
      ? ` with ${language.runtime}`
      : ''}
  {/snippet}
  {#snippet rest()}
    {#if step.state !== 'run'}<small>{ending}</small>{/if}
    {#if step.files?.length}
      <small class="also">{step.files.length} {step.files.length === 1 ? 'file' : 'files'}</small>
    {/if}
    {#if why}
      <span class="why-line" title={why}>{why}</span>
    {/if}
  {/snippet}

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
</StepDetails>

<style>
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
  .errors :global(.codehead span) {
    color: #f19a9a;
  }
</style>
