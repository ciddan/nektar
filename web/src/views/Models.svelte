<script lang="ts">
  import { onMount } from 'svelte'
  import { removalPreview, type LibraryModel, type ModelPull, type ModelRemoval } from '../lib/api'
  import { engine, refresh } from '../lib/engine.svelte'
  import Icon from '../lib/Icon.svelte'
  import { llama, loadLlama } from '../lib/llama-models.svelte'
  import LlamaModels from '../lib/LlamaModels.svelte'
  import { mascotAct } from '../lib/mascot/mascot'
  import { download, isActive, library as modelState, loadLibrary, pullPercent, remove, stopPull } from '../lib/model-library.svelte'
  import { go } from '../lib/router.svelte'
  import { levelsSaid } from '../lib/reasoning'
  import { settings } from '../lib/settings.svelte'
  import { byteSize, fmt, nf, pretty } from '../lib/util'

  const FILTERS = ['All', 'Installed', 'Not installed'] as const
  const KINDS = { chat: 'Chat', embedding: 'Embeddings', transcription: 'Transcription', decision: 'Decision' }
  const CAPABILITY_LABELS = new Set(['vision', 'reasoning', 'embeddings', 'decision', 'transcription'])
  let filter = $state<(typeof FILTERS)[number]>('All')
  let images = $state(false)
  let query = $state('')
  const library = $derived(modelState.data)
  const activePull = $derived(isActive(modelState.pull) ? modelState.pull : null)
  const failedPull = $derived(modelState.pull?.phase === 'failed' ? modelState.pull : null)
  const unconfirmed = $derived(modelState.pull?.phase === 'unconfirmed' ? modelState.pull : null)
  let removeDialog = $state<HTMLDialogElement>()
  let removing = $state<string | null>(null)
  let preview = $state<ModelRemoval | null>(null)
  let removeError = $state('')
  let previewRequest = 0

  const installed = $derived(library?.models.filter((m) => m.installed).length ?? 0)
  const byTag = $derived(new Map(library?.models.map((m) => [m.tag, m])))
  const visible = $derived.by(() => {
    const needle = query.trim().toLowerCase()
    return (library?.models ?? [])
      .filter((m) => {
        if (filter === 'Installed' && m.installed !== true) return false
        if (filter === 'Not installed' && m.installed !== false) return false
        if (images && !m.vision) return false
        return [pretty(m.tag), m.family, ...m.labels].some((text) => text.toLowerCase().includes(needle))
      })
      .toSorted((a, b) => Number(!!b.installed) - Number(!!a.installed) ||
        a.family.localeCompare(b.family) || (a.download_bytes ?? Infinity) - (b.download_bytes ?? Infinity) ||
        a.tag.localeCompare(b.tag))
  })

  function use(model: LibraryModel) {
    if (model.tag !== settings.model) mascotAct('flap')
    settings.model = model.tag
    go('chat')
  }

  async function refreshModels() {
    await loadLibrary(true)
    await refresh(true)
  }

  async function checkRemoval(tag: string) {
    const request = ++previewRequest
    preview = null
    try {
      const details = await removalPreview(tag)
      if (request === previewRequest) preview = details
    } catch (e) {
      if (request === previewRequest) removeError = e instanceof Error ? e.message : String(e)
    }
  }

  function askRemove(tag: string) {
    removing = tag
    removeError = ''
    removeDialog?.showModal()
    void checkRemoval(tag)
  }

  async function confirmRemove() {
    if (!removing || !preview || modelState.working) return
    const tag = removing
    removeError = ''
    try {
      await remove(tag, preview)
      removeDialog?.close()
    } catch (e) {
      removeError = e instanceof Error ? e.message : String(e)
      if (removeDialog?.open) void checkRemoval(tag)
    }
  }

  // with a llama-server, its models are a second section of the view
  const runner = $derived(llama.data?.configured ? settings.modelsRunner : 'flm')

  onMount(() => {
    void loadLibrary()
    void loadLlama()
  })

  /** what a listed model's row says of its reasoning levels, as Nektar worked them out */
  const levelsOf = (id: string) => levelsSaid(engine.models.find((m) => m.id === id)?.reasoning)
</script>

{#snippet failureMessage(job: ModelPull, inRow: boolean)}
  {@const [reason, ...output] = (job.message ?? '').split('\n')}
  <div class="notice pull-result" class:pull-result--row={inRow} role="alert">
    <strong>Download failed{inRow ? '' : ' · ' + pretty(job.model)}</strong>
    <span>{reason}</span>
    {#if output.length}
      <details>
        <summary>FastFlowLM output</summary>
        <pre>{output.join('\n')}</pre>
      </details>
    {/if}
  </div>
{/snippet}

<div class="page__body">
  <div class="wrap models-wrap">
    {#if llama.data?.configured}
      <div class="seg runner-switch" role="group" aria-label="Runner">
        <button aria-pressed={runner === 'flm'} onclick={() => (settings.modelsRunner = 'flm')}>
          NPU · FastFlowLM
        </button>
        <button aria-pressed={runner === 'llama'} onclick={() => (settings.modelsRunner = 'llama')}>
          llama.cpp
        </button>
      </div>
    {/if}
    {#if runner === 'llama'}
      <LlamaModels />
    {:else}
    <div class="hfbox models-filters">
      <label class="model-search">
        <Icon name="search" size="sm" />
        <input type="search" placeholder="Search models" aria-label="Search models" bind:value={query} />
      </label>
      <div class="seg" role="group" aria-label="Installation status">
        {#each FILTERS as option (option)}
          <button aria-pressed={filter === option} onclick={() => (filter = option)}>{option}</button>
        {/each}
      </div>
      <button class="sbtn imagetoggle" aria-pressed={images} onclick={() => (images = !images)}>
        <Icon name="image" size="sm" />Reads images
      </button>
    </div>

    {#if modelState.error}
      <div class="notice" role="status">{modelState.error} <button class="sbtn" disabled={modelState.loading} onclick={refreshModels}>Try again</button></div>
    {:else if !library}
      <p class="notice" role="status">Reading the FastFlowLM catalog…</p>
    {:else}
      <div class="facts model-storage">
        {#if !library.cli_error}<span><b>{nf(installed)}</b> installed</span>{/if}
        {#if library.disk_bytes != null}<span><Icon name="disk" size="sm" /><b>{byteSize(library.disk_bytes)}</b> on disk</span>{/if}
        {#if library.free_bytes != null}<span><b>{byteSize(library.free_bytes)}</b> free</span>{/if}
        <button class="sbtn model-refresh" aria-label="Refresh models" title="Refresh models" disabled={modelState.loading} onclick={refreshModels}>
          <Icon name="retry" size="sm" /><span>Refresh</span>
        </button>
      </div>
      {#if library.cli_error}
        <div class="notice" role="status">{library.cli_error} Run nektar from a shell that can run <code>flm</code>.</div>
      {:else if library.pull_error}
        <p class="notice" role="status">{library.pull_error}</p>
      {/if}
      {#if !library.loaded_known}
        <p class="notice" role="status">flm serve is not answering. You can still browse the local catalog.</p>
      {/if}
      {#if modelState.actionError}
        <p class="notice" role="alert">{modelState.actionError}</p>
      {/if}
      {#if failedPull && !visible.some((m) => m.tag === failedPull.model)}
        {@render failureMessage(failedPull, false)}
      {:else if unconfirmed && !visible.some((m) => m.tag === unconfirmed.model)}
        <p class="notice" role="status">{unconfirmed.message}</p>
      {:else if modelState.pull?.phase === 'cancelled'}
        <p class="notice" role="status">Download stopped · {pretty(modelState.pull.model)}. Partial files are kept for retry.</p>
      {/if}

      {#if !visible.length}
        <p class="notice">{library.models.length ? 'No matching models.' : 'No models found in the FastFlowLM catalog.'}</p>
      {:else}
        {#each ['chat', 'other'] as group (group)}
          {@const models = visible.filter((m) => (m.kind === 'chat') === (group === 'chat'))}
          {#if models.length}
            {@const label = group === 'chat' ? 'Chat models' : 'Other models'}
            <section aria-label={label}>
              <h2 class="sectlabel">{label}</h2>
              <ul class="card mlist">
                {#each models as m (m.tag)}
                  {@const name = pretty(m.tag)}
                  {@const details = [m.parameters, m.quantization, m.memory_gb != null ? fmt(m.memory_gb) + ' GB memory' : '', m.context ? nf(m.context) + ' context' : ''].filter(Boolean)}
                  {@const base = m.base_model ? byTag.get(m.base_model) : undefined}
                  {@const failed = failedPull?.model === m.tag ? failedPull : null}
                  {@const job = activePull?.model === m.tag ? activePull : null}
                  {@const onDisk = !job && m.installed ? m.disk_bytes : null}
                  {@const incompatibility = m.availability_error ?? (modelState.pull?.model === m.tag && modelState.pull.phase === 'incompatible' ? modelState.pull.message : null)}
                  <li class="mrow model-row">
                    <span class="mrow__icon"><Icon name="cube" size="sm" /></span>
                    <div class="model-identity">
                      <div class="mrow__name" title={m.tag}>{name}</div>
                      {#if details.length}<div class="mrow__sub">{details.join(' · ')}</div>{/if}
                      {#if m.base_model}<div class="mrow__sub">Base model · {pretty(m.base_model)}</div>{/if}
                    </div>
                    <div class="mrow__tags">
                      {#if m.kind !== 'chat'}<span class="badge badge--plain">{KINDS[m.kind]}</span>{/if}
                      {#if m.vision}<span class="badge badge--plain">Reads images</span>{/if}
                      {#if levelsOf(m.tag)}<span class="badge badge--plain">{levelsOf(m.tag)}</span>
                      {:else if m.reasoning}<span class="badge badge--plain">Reasons</span>{/if}
                      {#each m.labels.filter((label) => !CAPABILITY_LABELS.has(label)) as label, i (i)}
                        <span class="badge badge--plain">{label.replaceAll('-', ' ')}</span>
                      {/each}
                    </div>
                    <div class="mrow__size" title={onDisk === null ? undefined : 'On disk'}>
                      {#if onDisk !== null}{byteSize(onDisk)}{/if}
                    </div>
                    <div class="mrow__act model-actions">
                      {#if m.tag === settings.model}<span class="badge badge--accent">In use</span>{/if}
                      {#if m.loaded}<span class="badge badge--info">Loaded</span>{/if}
                      {#if job}
                        {@const percent = pullPercent(job)}
                        <div class="pull-row">
                          <!-- the size column beside it has the total -->
                          <span class="sub pull-text" title={job.bytes_total ? `${byteSize(job.bytes_done)} of ${byteSize(job.bytes_total)}` : undefined}>
                            {#if job.phase === 'cancelling'}Stopping…
                            {:else if job.phase === 'verifying'}Verifying…
                            {:else if percent === null}{job.bytes_done ? byteSize(job.bytes_done) + ' downloaded' : 'Downloading…'}
                            {:else}{percent}% · {byteSize(job.bytes_done)}
                            {/if}
                          </span>
                          <progress aria-label={'Downloading ' + name} max="100" value={percent ?? undefined}></progress>
                        </div>
                        {#if job.phase === 'downloading'}
                          <button class="sbtn" aria-label={'Stop ' + name} disabled={modelState.working} onclick={() => stopPull(job.id)}>Stop</button>
                        {/if}
                      {:else if m.installed}
                        {#if m.tag !== settings.model && !m.loaded}
                          <span class="sub">Installed</span>
                        {/if}
                        {#if m.kind === 'chat' && engine.online && engine.models.some((candidate) => candidate.id === m.tag)}
                          <button class="sbtn" aria-label={'Use ' + name} onclick={() => use(m)}>Use</button>
                        {/if}
                      {:else if incompatibility}
                        <span class="sub">Incompatible</span>
                      {:else if unconfirmed?.model === m.tag}
                        <button class="sbtn" disabled={modelState.loading} onclick={refreshModels}>Refresh status</button>
                      {:else if m.installed === null}
                        <span class="sub">Status unknown</span>
                      {:else}
                        {#if m.on_disk && !failed}
                          <span class="sub">{base?.installed === false ? 'Needs base model' : 'Incomplete'}</span>
                        {/if}
                        <button
                          class="sbtn"
                          aria-label={(failed ? 'Retry download for ' : 'Download ') + name}
                          disabled={!!(modelState.working || activePull || library.pull_error || library.cli_error)}
                          onclick={() => download(m.tag)}
                        >
                          <Icon name={failed ? 'retry' : 'download'} size="sm" />{failed ? 'Retry' : 'Download'}
                        </button>
                      {/if}
                      {#if m.on_disk && !job}
                        <button class="sbtn" aria-label={'Remove ' + name} disabled={!!(modelState.working || activePull || library.pull_error || library.cli_error)} onclick={() => askRemove(m.tag)}>
                          Remove
                        </button>
                      {/if}
                    </div>
                    {#if incompatibility && !m.installed && !job}
                      <p class="notice pull-result--row" role="status">{incompatibility}</p>
                    {:else if unconfirmed?.model === m.tag && !m.installed}
                      <p class="notice pull-result--row" role="status">{unconfirmed.message}</p>
                    {:else if failed}
                      {@render failureMessage(failed, true)}
                    {/if}
                  </li>
                {/each}
              </ul>
            </section>
          {/if}
        {/each}
      {/if}
    {/if}
    {/if}
  </div>
</div>

<dialog
  class="card remove-dialog"
  aria-labelledby="remove-model-title"
  bind:this={removeDialog}
  oncancel={(e) => { if (modelState.working) e.preventDefault() }}
  onclose={() => { previewRequest++; removing = null; preview = null }}
>
  <h2 class="h2" id="remove-model-title">Remove {pretty(removing)}?</h2>
  {#if preview}
    <p>{preview.disk_bytes == null ? 'The model files will be removed.' : byteSize(preview.disk_bytes) + ' of model files will be removed.'}
      You can download the model again.</p>
    {#if preview.shared.length}
      <p>These models share the same files and will also be removed.</p>
      <ul>{#each preview.shared as tag (tag)}<li>{pretty(tag)}</li>{/each}</ul>
    {/if}
    {#if preview.dependants.length}
      <p>These models need those files. Their own files stay on disk.</p>
      <ul>{#each preview.dependants as tag (tag)}<li>{pretty(tag)}</li>{/each}</ul>
    {/if}
    {#if preview.loaded?.length}
      <p>FastFlowLM currently has {preview.loaded.map(pretty).join(', ')} in memory. Removing the files leaves the loaded model in memory.</p>
    {/if}
  {:else if !removeError}
    <p>Checking the model files…</p>
  {/if}
  {#if removeError}<p class="notice remove-error" role="alert">{removeError}</p>{/if}
  <div class="row remove-controls">
    <form method="dialog"><button class="sbtn" disabled={modelState.working}>Cancel</button></form>
    <button class="sbtn remove-button" disabled={!preview || modelState.working} onclick={confirmRemove}>
      {modelState.working ? 'Removing…' : 'Remove model'}
    </button>
  </div>
</dialog>

<style>
  .hfbox {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 8px 8px 14px;
    border: 1.5px solid var(--line);
    border-radius: 14px;
    background: var(--surface);
  }
  .hfbox input {
    flex: 1;
    min-width: 0;
    border: 0;
    outline: 0;
    background: transparent;
    color: var(--ink);
    font: inherit;
    font-size: 14.5px;
  }
  .page__body {
    container-type: inline-size;
  }
  .models-wrap {
    max-width: 1280px;
  }
  .runner-switch {
    align-self: flex-start;
  }
  .models-filters {
    flex-wrap: wrap;
    gap: 8px;
  }
  .model-search {
    display: flex;
    flex: 1 1 220px;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }
  .model-search :global(.ic) {
    color: var(--ink-muted);
  }
  .model-search:focus-within {
    outline: 2px solid var(--accent);
    outline-offset: 3px;
    border-radius: 6px;
  }
  .imagetoggle[aria-pressed='true'] {
    color: var(--accent-text);
    background: var(--accent-tint);
  }
  .models-wrap :global(.model-storage) {
    align-items: center;
    min-height: 34px;
  }
  .models-wrap :global(.model-storage span) {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }
  .model-refresh {
    margin-left: auto;
  }
  .models-wrap :global(.sectlabel) {
    margin: 0 0 6px 2px;
    color: var(--ink-muted);
  }
  .models-wrap :global(.mlist) {
    margin: 0;
    list-style: none;
  }
  .models-wrap :global(.model-row) {
    grid-template-columns: 42px minmax(0, 3fr) minmax(0, 2fr) 78px 200px;
    gap: 14px;
  }
  .models-wrap :global(.model-identity) {
    overflow-wrap: anywhere;
  }
  .models-wrap :global(.model-row :is(.mrow__tags, .mrow__size)) {
    display: flex;
  }
  .models-wrap :global(.model-row .mrow__size) {
    justify-content: flex-end;
  }
  .models-wrap :global(.model-actions) {
    gap: 6px;
    flex-wrap: wrap;
    align-items: center;
  }
  .models-wrap :global(.model-actions .sub) {
    margin: 0;
  }
  .pull-row {
    display: grid;
    gap: 4px;
    flex: 1;
    min-width: 90px;
  }
  /* one line, whatever the numbers, so the row doesn't change height as they grow */
  .pull-text {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    font-variant-numeric: tabular-nums;
  }
  progress {
    display: block;
    width: 100%;
    height: 7px;
    accent-color: var(--accent);
  }
  .pull-result {
    flex-direction: column;
    overflow-wrap: anywhere;
  }
  .pull-result summary {
    cursor: pointer;
    color: var(--ink-soft);
  }
  .pull-result pre {
    margin-bottom: 0;
    white-space: pre-wrap;
  }
  .models-wrap :global(.pull-result--row) {
    grid-column: 2 / -1;
    margin-bottom: 4px;
  }
  .remove-dialog {
    max-width: min(460px, calc(100vw - 32px));
    color: var(--ink);
    overflow-wrap: anywhere;
  }
  .remove-dialog::backdrop {
    background: #0008;
  }
  .remove-dialog p {
    margin: 10px 0;
  }
  .remove-dialog ul {
    margin: 0 0 12px;
    padding-left: 24px;
  }
  .remove-error {
    white-space: pre-wrap;
  }
  .remove-controls {
    justify-content: flex-end;
  }
  .remove-button:not(:disabled) {
    color: var(--del);
  }
  @container (max-width: 880px) {
    .models-wrap :global(.model-row) {
      grid-template-columns: 34px minmax(0, 1fr) minmax(0, auto);
      gap: 6px 12px;
    }
    .models-wrap :global(.model-row .mrow__icon) {
      grid-column: 1;
      grid-row: 1;
      width: 34px;
      height: 34px;
    }
    .models-wrap :global(.model-identity),
    .models-wrap :global(.mrow__tags) {
      grid-column: 2;
    }
    .models-wrap :global(.mrow__tags:empty) {
      display: none;
    }
    .models-wrap :global(.model-row .mrow__size) {
      grid-column: 3;
      grid-row: 1;
    }
    .models-wrap :global(.model-actions) {
      grid-column: 3;
    }
  }
  @container (max-width: 460px) {
    .models-wrap {
      padding-inline: 14px;
    }
    .models-wrap :global(.mlist) {
      padding-inline: 12px;
    }
    .models-wrap :global(.model-storage) {
      gap: 8px;
    }
    .model-refresh {
      padding-inline: 8px;
    }
    .model-refresh span {
      display: none;
    }
    .models-wrap :global(.mrow__tags),
    .models-wrap :global(.model-actions) {
      grid-column: 2 / -1;
    }
    .models-wrap :global(.model-actions) {
      justify-content: flex-start;
    }
  }
</style>
