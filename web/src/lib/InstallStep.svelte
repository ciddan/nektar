<script lang="ts">
  // Packages the server installed for the model's code: a line that says how many and for what
  // ("Installed 42 npm packages for tools, 18 MB"), opening to the versions asked for, what the
  // filter left out and why, and, when the install failed, the end of what the installer
  // printed. Red when nothing was installed.
  import CodeBlock from './CodeBlock.svelte'
  import type { InstallStep } from './convs.svelte'
  import Icon from './Icon.svelte'
  import { byteSize, nf } from './util'

  let { step }: { step: InstallStep } = $props()

  const KINDS = { node: 'npm', deno: 'Deno', python: 'Python' } as const
  const kind = $derived(step.language ? `${KINDS[step.language]} ` : '')
  const verb = $derived(
    step.state === 'run'
      ? 'Installs'
      : step.state === 'err'
        ? "Couldn't install"
        : step.state === 'stopped'
          ? 'Stopped installing'
          : 'Installed',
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

<details class="install is-{step.state}">
  <summary>
    <Icon name="download" size="sm" />
    <span>
      {verb} <b>{what}</b>{step.for ? ' for ' : ''}{#if step.for}<b>{step.for}</b>{/if}
    </span>
    {#if step.state === 'run'}
      <span class="dots"><i></i><i></i><i></i></span>
    {:else if step.state === 'ok'}
      <small>{byteSize(step.size ?? 0)}</small>
    {:else if step.state === 'stopped'}
      <small>stopped by you</small>
    {/if}
    {#if dropped.length}
      <small class="left-out">{dropped.length} left out</small>
    {/if}
    <Icon name="chev" size="sm" />
  </summary>
  <div class="install__body">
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
  </div>
</details>

<style>
  .install {
    min-width: 0;
    max-width: 100%;
    border: 1px solid var(--line);
    border-radius: 12px;
    background: var(--surface);
  }
  .install.is-err {
    border-color: color-mix(in srgb, var(--del) 45%, var(--line));
  }
  .install > summary {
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
  .install > summary::-webkit-details-marker {
    display: none;
  }
  .install > summary:hover {
    color: var(--ink);
  }
  .install b {
    color: var(--ink-soft);
    font-weight: 600;
  }
  .install small {
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
  }
  .left-out::before {
    content: '· ';
  }
  /* the chevron, at the end: right while closed, down when open */
  .install > summary > :global(.ic:last-child) {
    margin-left: auto;
    transform: rotate(-90deg);
    transition: transform 0.2s ease;
  }
  .install[open] > summary > :global(.ic:last-child) {
    transform: none;
  }
  @media (prefers-reduced-motion: reduce) {
    .install > summary > :global(.ic:last-child) {
      transition: none;
    }
  }
  .install__body {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 0 13px 12px;
    font-size: 12.5px;
  }
  .install__body ul {
    margin: 0;
    padding-left: 18px;
    color: var(--ink-muted);
  }
  .errors :global(.codeblock) {
    border-color: color-mix(in srgb, var(--del) 45%, var(--line-soft));
  }
  .why {
    margin: 0;
    font-size: 13px;
    color: var(--del);
  }
  .quiet {
    margin: 0;
    color: var(--ink-muted);
  }
</style>
