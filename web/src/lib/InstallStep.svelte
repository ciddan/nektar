<script lang="ts">
  // Packages the server installed for the model's code: a line that says how many and for what
  // ("Installed 42 npm packages for tools, 18 MB"), opening to the versions asked for, what the
  // filter left out and why, and, when the install failed, the end of what the installer
  // printed. Red when nothing was installed.
  import CodeBlock from './CodeBlock.svelte'
  import type { InstallStep } from './convs.svelte'
  import StepDetails from './StepDetails.svelte'
  import { stepVerb } from './turn-work'
  import { byteSize, nf } from './util'

  let { step }: { step: InstallStep } = $props()

  const KINDS = { node: 'npm', deno: 'Deno', python: 'Python' } as const
  const kind = $derived(step.language ? `${KINDS[step.language]} ` : '')
  const verb = $derived(
    stepVerb(step, {
      going: 'Installs',
      ok: 'Installed',
      err: "Couldn't install",
      stopped: 'Stopped installing',
    }),
  )
  // how many, once it is installed; else what was asked for
  const what = $derived(
    step.count !== undefined
      ? `${nf(step.count)} ${kind}${step.count === 1 ? 'package' : 'packages'}`
      : step.packages?.length
        ? step.packages.join(', ')
        : `${kind}packages`,
  )
  const dropped = $derived(step.dropped ?? [])
</script>

<StepDetails kind="install" state={step.state} icon="download" going={step.state === 'run'}>
  {#snippet said()}
    {verb} <b>{what}</b>{step.for ? ' for ' : ''}{#if step.for}<b>{step.for}</b>{/if}
  {/snippet}
  {#snippet rest()}
    {#if step.state === 'ok'}
      <small>{byteSize(step.size ?? 0)}</small>
    {:else if step.state === 'stopped'}
      <small>stopped by you</small>
    {/if}
    {#if dropped.length}
      <small class="also left-out">{dropped.length} left out</small>
    {/if}
  {/snippet}

  {#if step.err}
    <p class="why">{step.err}</p>
  {/if}
  {#if step.installed?.length}
    <ul class="installed">
      {#each step.installed as [name, version], i (`${i} ${name}`)}
        <li><b>{name}</b> {version}</li>
      {/each}
    </ul>
  {/if}
  {#if step.path}
    <p class="quiet">The code finds them in {step.path}{step.installer ? `, installed with ${step.installer}` : ''}.</p>
  {/if}
  {#if dropped.length}
    <p class="quiet">Left out, as packages come from the registries alone:</p>
    <ul class="dropped">
      {#each dropped as [what, why], i (i)}
        <li><b>{what}</b>: {why}</li>
      {/each}
    </ul>
  {/if}
  {#if step.lock}
    <p class="quiet">The lockfile {step.lock}.</p>
  {/if}
  {#if step.output}
    <div class="errors"><CodeBlock code={step.output} lang="output" /></div>
  {/if}
  {#if step.state === 'stopped'}
    <p class="quiet">You stopped it before it ended.</p>
  {/if}
</StepDetails>

<style>
  ul {
    margin: 0;
    padding-left: 18px;
    font-size: 12.5px;
    color: var(--ink-muted);
  }
  li b {
    color: var(--ink-soft);
    font-weight: 600;
  }
</style>
