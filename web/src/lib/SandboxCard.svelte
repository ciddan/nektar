<script lang="ts">
  // Settings' "Running code": the switch, and the sandbox the model runs code in:
  // whether Podman and the image are there, the image's build as it goes, and what it has. And
  // the user's own git hosts, which the server may clone repositories from for the code.
  // Settings loads the sandbox's state, and builds it if it's wanted, as it opens.
  import { buildSandbox, codeOn, loadSandbox, sandbox, sandboxState, turnAdvancedTools } from './sandbox.svelte'
  import { hostsFrom, whyNoMatch } from './git-hosts'
  import {
    CLONE_MB,
    CODE_FILES,
    CODE_MEMORY,
    CODE_OUTPUT,
    CODE_RUNS,
    CODE_SCRATCH_MB,
    CODE_SWAP,
    CODE_TIME,
    CODE_VIEWS,
    DOWNLOAD_MB,
    DOWNLOAD_TIME,
    DOWNLOADS,
    PACKAGE_CACHE_MB,
    PACKAGES_MB,
    settings,
    within,
  } from './settings.svelte'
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
    <div class="field">
      <label for="code-runs">Runs in one answer <small>up to {CODE_RUNS.most}</small></label>
      <input
        id="code-runs"
        class="input"
        type="number"
        min={CODE_RUNS.least}
        max={CODE_RUNS.most}
        value={settings.codeRuns}
        onchange={(e) => {
          settings.codeRuns = within(e.currentTarget.valueAsNumber, CODE_RUNS)
          e.currentTarget.value = String(settings.codeRuns)
        }}
      />
    </div>
    <div class="field">
      <label for="code-output">Output the model reads <small>characters a run, up to {CODE_OUTPUT.most}</small></label>
      <input
        id="code-output"
        class="input"
        type="number"
        min={CODE_OUTPUT.least}
        max={CODE_OUTPUT.most}
        value={settings.codeOutput}
        onchange={(e) => {
          settings.codeOutput = within(e.currentTarget.valueAsNumber, CODE_OUTPUT)
          e.currentTarget.value = String(settings.codeOutput)
        }}
      />
    </div>
    <div class="field">
      <label for="code-time">Time a run may take <small>seconds, up to {CODE_TIME.most}</small></label>
      <input
        id="code-time"
        class="input"
        type="number"
        min={CODE_TIME.least}
        max={CODE_TIME.most}
        value={settings.codeTime}
        onchange={(e) => {
          settings.codeTime = within(e.currentTarget.valueAsNumber, CODE_TIME)
          e.currentTarget.value = String(settings.codeTime)
        }}
      />
    </div>
    <div class="field">
      <label for="code-memory">Memory a run may use <small>GB, up to {CODE_MEMORY.most}</small></label>
      <input
        id="code-memory"
        class="input"
        type="number"
        min={CODE_MEMORY.least}
        max={CODE_MEMORY.most}
        value={settings.codeMemory}
        onchange={(e) => {
          settings.codeMemory = within(e.currentTarget.valueAsNumber, CODE_MEMORY)
          e.currentTarget.value = String(settings.codeMemory)
        }}
      />
    </div>
    <div class="field">
      <label for="code-swap">Swap a run may use <small>GB besides its memory, up to {CODE_SWAP.most}</small></label>
      <input
        id="code-swap"
        class="input"
        type="number"
        min={CODE_SWAP.least}
        max={CODE_SWAP.most}
        value={settings.codeSwap}
        onchange={(e) => {
          settings.codeSwap = within(e.currentTarget.valueAsNumber, CODE_SWAP)
          e.currentTarget.value = String(settings.codeSwap)
        }}
      />
    </div>
    <div class="field">
      <label for="code-files">Files kept <small>an answer, up to {CODE_FILES.most}</small></label>
      <input
        id="code-files"
        class="input"
        type="number"
        min={CODE_FILES.least}
        max={CODE_FILES.most}
        value={settings.codeFiles}
        onchange={(e) => {
          settings.codeFiles = within(e.currentTarget.valueAsNumber, CODE_FILES)
          e.currentTarget.value = String(settings.codeFiles)
        }}
      />
    </div>
    <div class="field">
      <label for="code-views">Pictures the model looks at <small>an answer, up to {CODE_VIEWS.most}</small></label>
      <input
        id="code-views"
        class="input"
        type="number"
        min={CODE_VIEWS.least}
        max={CODE_VIEWS.most}
        value={settings.codeViews}
        onchange={(e) => {
          settings.codeViews = within(e.currentTarget.valueAsNumber, CODE_VIEWS)
          e.currentTarget.value = String(settings.codeViews)
        }}
      />
    </div>
    <div class="field">
      <label for="code-scratch"
        >Scratch folder <small>MB, the model's own files, kept with the chat, up to {CODE_SCRATCH_MB.most}</small></label
      >
      <input
        id="code-scratch"
        class="input"
        type="number"
        min={CODE_SCRATCH_MB.least}
        max={CODE_SCRATCH_MB.most}
        value={settings.codeScratchMb}
        onchange={(e) => {
          settings.codeScratchMb = within(e.currentTarget.valueAsNumber, CODE_SCRATCH_MB)
          e.currentTarget.value = String(settings.codeScratchMb)
        }}
      />
    </div>
  </div>
  <small class="sub">
    How often the model may run code before it has to answer, and how much of what each run prints it reads:
    more lets it explore a repository further, and fills its context faster. A run that takes longer is stopped,
    and one that needs more memory fails. Of the files the code writes for you, at most this many are kept, 50 MB in
    all.
  </small>

  <div class="grid2">
    <div class="field">
      <label for="download-mb">File a download may be <small>MB, up to {DOWNLOAD_MB.most}</small></label>
      <input
        id="download-mb"
        class="input"
        type="number"
        min={DOWNLOAD_MB.least}
        max={DOWNLOAD_MB.most}
        value={settings.downloadMb}
        onchange={(e) => {
          settings.downloadMb = within(e.currentTarget.valueAsNumber, DOWNLOAD_MB)
          e.currentTarget.value = String(settings.downloadMb)
        }}
      />
    </div>
    <div class="field">
      <label for="download-time">Time a download may take <small>seconds, up to {DOWNLOAD_TIME.most}</small></label>
      <input
        id="download-time"
        class="input"
        type="number"
        min={DOWNLOAD_TIME.least}
        max={DOWNLOAD_TIME.most}
        value={settings.downloadTime}
        onchange={(e) => {
          settings.downloadTime = within(e.currentTarget.valueAsNumber, DOWNLOAD_TIME)
          e.currentTarget.value = String(settings.downloadTime)
        }}
      />
    </div>
    <div class="field">
      <label for="downloads">Downloads in one answer <small>up to {DOWNLOADS.most}</small></label>
      <input
        id="downloads"
        class="input"
        type="number"
        min={DOWNLOADS.least}
        max={DOWNLOADS.most}
        value={settings.downloads}
        onchange={(e) => {
          settings.downloads = within(e.currentTarget.valueAsNumber, DOWNLOADS)
          e.currentTarget.value = String(settings.downloads)
        }}
      />
    </div>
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
    <div class="field">
      <label for="clone-mb">Repository a clone may be <small>MB on disk, history included, up to {CLONE_MB.most}</small></label>
      <input
        id="clone-mb"
        class="input"
        type="number"
        min={CLONE_MB.least}
        max={CLONE_MB.most}
        value={settings.cloneMb}
        onchange={(e) => {
          settings.cloneMb = within(e.currentTarget.valueAsNumber, CLONE_MB)
          e.currentTarget.value = String(settings.cloneMb)
        }}
      />
    </div>
  </div>
  <small class="sub">A larger repository isn't cloned. One that is stays with its chat until the chat is deleted.</small>

  <div class="grid2">
    <div class="field">
      <label for="packages-mb">Packages a chat may have <small>MB each language, up to {PACKAGES_MB.most}</small></label>
      <input
        id="packages-mb"
        class="input"
        type="number"
        min={PACKAGES_MB.least}
        max={PACKAGES_MB.most}
        value={settings.packagesMb}
        onchange={(e) => {
          settings.packagesMb = within(e.currentTarget.valueAsNumber, PACKAGES_MB)
          e.currentTarget.value = String(settings.packagesMb)
        }}
      />
    </div>
    <div class="field">
      <label for="package-cache-mb">Download cache <small>MB, every chat's, {PACKAGE_CACHE_MB.least} to {PACKAGE_CACHE_MB.most}</small></label>
      <input
        id="package-cache-mb"
        class="input"
        type="number"
        min={PACKAGE_CACHE_MB.least}
        max={PACKAGE_CACHE_MB.most}
        value={settings.packageCacheMb}
        onchange={(e) => {
          settings.packageCacheMb = within(e.currentTarget.valueAsNumber, PACKAGE_CACHE_MB)
          e.currentTarget.value = String(settings.packageCacheMb)
        }}
      />
    </div>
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
