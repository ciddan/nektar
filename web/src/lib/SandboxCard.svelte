<script lang="ts">
  // Settings' "Advanced tool calling": the switch, and the sandbox the model runs code in:
  // whether Podman and the image are there, the image's build as it goes, and what it has. And
  // the user's own git hosts, which the server may clone repositories from for the code.
  import { onMount } from 'svelte'
  import {
    buildIfWanted,
    buildSandbox,
    loadSandbox,
    sandbox,
    stopFollowing,
    turnAdvancedTools,
  } from './sandbox.svelte'
  import { hostsFrom, whyNoMatch } from './git-hosts'
  import { settings } from './settings.svelte'
  import Switch from './Switch.svelte'

  onMount(() => {
    void loadSandbox().then(buildIfWanted)
    return stopFollowing
  })

  const status = $derived(sandbox.status)

  const shown = $derived.by(() => {
    if (!status) return { ok: false, text: sandbox.error || 'Asking the server…' }
    if (!status.podman) return { ok: false, text: 'Podman isn’t installed' }
    if (status.building) return { ok: false, text: 'Building the sandbox…' }
    if (status.failed) return { ok: false, text: 'The build failed' }
    if (!status.image) return { ok: false, text: 'Not built yet' }
    return { ok: true, text: 'The sandbox is ready' }
  })

  // the hosts listed that can never match a URL to clone, each with why
  const unmatched = $derived(
    settings.gitHosts.flatMap((host) => {
      const why = whyNoMatch(host)
      return why ? [{ host, why }] : []
    }),
  )

  // the build's output follows its last line
  let output: HTMLPreElement | undefined = $state()
  $effect(() => {
    void status?.output.length
    if (output) output.scrollTop = output.scrollHeight
  })
</script>

<div class="card form" id="advanced-tools">
  <h2 class="h2">Advanced tool calling</h2>
  <label class="row">
    <Switch
      on={settings.advancedTools}
      label={settings.advancedTools ? 'Turn off advanced tool calling' : 'Turn on advanced tool calling'}
      disabled={!settings.advancedTools && status?.podman === false}
      onchange={turnAdvancedTools}
    />
    <span>Let the model run code in a sandbox</span>
  </label>
  <p class="sub" style="margin:0">
    The model can run Python, JavaScript, TypeScript or a shell script in a container of its own, with no network and nothing of this
    machine but the files of the chat. Each picture and document is kept as it was attached, for the code to
    read, beside what the model reads (the picture scaled down, the document's text); it can be saved from its
    message. Exported conversations name these files but don't hold them.
  </p>
  {#if status && !status.image && !status.building}
    <p class="sub" style="margin:0">
      {status.podman
        ? 'Turning it on builds the sandbox the first time, which downloads about 300 MB and takes about 1 GB on disk.'
        : 'The sandbox runs in Podman: install it (sudo dnf install podman, or sudo pacman -S podman), then check again.'}
    </p>
  {/if}

  <div class="row">
    <span class="status" data-ok={String(shown.ok)}><i></i>{shown.text}</span>
    {#if status?.podman && !status.building && (status.failed || (settings.advancedTools && !status.image))}
      <button class="sbtn" onclick={buildSandbox}>{status.failed ? 'Build again' : 'Build the sandbox'}</button>
    {/if}
    {#if status && !status.podman}
      <button class="sbtn" onclick={loadSandbox}>Check again</button>
    {/if}
  </div>
  {#if sandbox.error && status}<p class="problem">{sandbox.error}</p>{/if}
  {#if status?.failed}<p class="problem">{status.failed}</p>{/if}
  {#if status?.output.length && (status.building || status.failed)}
    <pre class="output" bind:this={output} aria-label="The build's output">{status.output.join('\n')}</pre>
  {/if}
  {#if status?.inventory}
    <details class="inventory">
      <summary>What the sandbox has</summary>
      <pre class="output">{status.inventory}</pre>
    </details>
  {/if}

  <div class="field">
    <label for="git-hosts">Your own git hosts <small>one a line, as host or host:port</small></label>
    <textarea
      id="git-hosts"
      class="input"
      rows="3"
      spellcheck="false"
      placeholder={'git.example.lan\n192.168.1.10:3000'}
      value={settings.gitHosts.join('\n')}
      onchange={(e) => (settings.gitHosts = hostsFrom(e.currentTarget.value))}
    ></textarea>
    {#each unmatched as { host, why } (host)}
      <p class="problem"><code>{host}</code> won't match: {why}.</p>
    {/each}
    <small class="sub">
      For the code it runs, the model can have Nektar clone public repositories from GitHub and GitLab, over
      https and with no password. It can clone from a git server of your own only when it is listed here: none
      on your network is reachable otherwise.
    </small>
  </div>
</div>

<style>
  .output {
    margin: 0;
    max-height: 240px;
    overflow: auto;
    padding: 10px 12px;
    border-radius: 10px;
    background: var(--code-bg);
    color: var(--ink-soft);
    font: 12px/1.5 var(--mono);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .problem {
    margin: 0;
    color: var(--del);
    font-size: 13px;
  }
  .inventory > summary {
    cursor: pointer;
    font-size: 13px;
    color: var(--ink-muted);
    margin-bottom: 8px;
  }
</style>
