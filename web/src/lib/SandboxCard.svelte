<script lang="ts">
  // Settings' "Running code": the switch, and the sandbox the model runs code in:
  // whether Podman and the image are there, the image's build as it goes, and what it has. And
  // the user's own git hosts, which the server may clone repositories from for the code.
  // Settings loads the sandbox's state, and builds it if it's wanted, as it opens.
  import { buildSandbox, codeOn, loadSandbox, sandbox, sandboxState, turnAdvancedTools } from './sandbox.svelte'
  import { hostsFrom, whyNoMatch } from './git-hosts'
  import LimitField from './LimitField.svelte'
  import { settings } from './settings.svelte'
  import Switch from './Switch.svelte'

  const status = $derived(sandbox.status)

  const shown = $derived(sandboxState())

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
  <h2 class="h2">Running code</h2>
  <label class="row">
    <Switch
      on={codeOn()}
      label={codeOn() ? 'Turn off running code' : 'Turn on running code'}
      disabled={status?.podman === false}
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
        ? 'The sandbox is built when it’s first needed, which downloads about 300 MB and takes about 1 GB on disk.'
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

  <div class="grid2">
    <LimitField
      id="code-runs"
      limit="codeRuns"
      label="Runs in one answer"
      hint={({ most }) => `up to ${most}`}
    />
    <LimitField
      id="code-output"
      limit="codeOutput"
      label="Output the model reads"
      hint={({ most }) => `characters a run, up to ${most}`}
    />
    <LimitField
      id="code-time"
      limit="codeTime"
      label="Time a run may take"
      hint={({ most }) => `seconds, up to ${most}`}
    />
    <LimitField
      id="code-memory"
      limit="codeMemory"
      label="Memory a run may use"
      hint={({ most }) => `GB, up to ${most}`}
    />
    <LimitField
      id="code-swap"
      limit="codeSwap"
      label="Swap a run may use"
      hint={({ most }) => `GB besides its memory, up to ${most}`}
    />
    <LimitField
      id="code-files"
      limit="codeFiles"
      label="Files kept"
      hint={({ most }) => `an answer, up to ${most}`}
    />
    <LimitField
      id="code-out"
      limit="codeOutMb"
      label="Room for files"
      hint={({ most }) => `MB in all, up to ${most}`}
    />
    <LimitField
      id="code-views"
      limit="codeViews"
      label="Pictures the model looks at"
      hint={({ most }) => `an answer, up to ${most}`}
    />
    <LimitField
      id="code-scratch"
      limit="codeScratchMb"
      label="Scratch folder"
      hint={({ most }) => `MB, the model's own files, kept with the chat, up to ${most}`}
    />
    <LimitField
      id="code-tmp"
      limit="codeTmpMb"
      label="Temporary folder"
      hint={({ least, most }) => `MB, /tmp, gone after the answer, ${least} to ${most}`}
    />
  </div>
  <small class="sub">
    How often the model may run code before it has to answer, and how much of what each run prints it reads:
    more lets it explore a repository further, and fills its context faster. A run that takes longer is stopped,
    and one that needs more memory fails. Of the files the code writes for you, at most this many are kept, and
    a file that no longer fits the room for them can't be written. That room, the scratch folder and the
    temporary one are in the sandbox's memory: with more of any, let a run use more memory too.
  </small>

  <div class="grid2">
    <LimitField
      id="download-mb"
      limit="downloadMb"
      label="File a download may be"
      hint={({ most }) => `MB, up to ${most}`}
    />
    <LimitField
      id="download-time"
      limit="downloadTime"
      label="Time a download may take"
      hint={({ most }) => `seconds, up to ${most}`}
    />
    <LimitField
      id="downloads"
      limit="downloads"
      label="Downloads in one answer"
      hint={({ most }) => `up to ${most}`}
    />
  </div>
  <small class="sub">
    The model can have Nektar download a file from a public web address for its code: a map, a dataset, a PDF. Nektar
    fetches it, as it opens pages, and the code reads it in the sandbox, which stays offline. It's kept with the
    chat, and shows on the Files page. A larger file, or one that takes longer, isn't kept.
  </small>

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
  <div class="grid2">
    <LimitField
      id="clone-mb"
      limit="cloneMb"
      label="Repository a clone may be"
      hint={({ most }) => `MB on disk, history included, up to ${most}`}
    />
    <LimitField
      id="clones"
      limit="clones"
      label="Clones in one answer"
      hint={({ most }) => `up to ${most}`}
    />
  </div>
  <small class="sub">A larger repository isn't cloned. One that is stays with its chat until the chat is deleted.</small>

  <div class="grid2">
    <LimitField
      id="packages-mb"
      limit="packagesMb"
      label="Packages a chat may have"
      hint={({ most }) => `MB each language, up to ${most}`}
    />
    <LimitField
      id="package-cache-mb"
      limit="packageCacheMb"
      label="Download cache"
      hint={({ least, most }) => `MB, every chat's, ${least} to ${most}`}
    />
    <LimitField
      id="installs"
      limit="installs"
      label="Installs in one answer"
      hint={({ most }) => `up to ${most}`}
    />
  </div>
  <small class="sub">
    The model can have Nektar install npm, JSR and PyPI packages for its code. An install that would take more is
    stopped. What the registries send is kept in one cache for the next install, and the oldest go once it's full.
  </small>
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
