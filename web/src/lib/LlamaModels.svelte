<script lang="ts">
  // The Models view's llama.cpp section: the models Nektar registered, adding one (downloaded from
  // Hugging Face or from files on this computer), the download under way, and removing one.
  import { onMount } from 'svelte'
  import type { LlamaModel, Model } from './api'
  import AddLlamaModel from './AddLlamaModel.svelte'
  import LlamaRunOptions from './LlamaRunOptions.svelte'
  import { engine } from './engine.svelte'
  import Icon from './Icon.svelte'
  import {
    isPulling,
    llama,
    loadLlama,
    pullPercent,
    removeModel,
    stopDownload,
  } from './llama-models.svelte'
  import { mascotAct } from './mascot/mascot'
  import { go } from './router.svelte'
  import { levelsSaid } from './reasoning'
  import { settings } from './settings.svelte'
  import { byteSize, nf, pretty } from './util'

  const listing = $derived(llama.data)
  // a llama-server started outside Nektar reads Nektar's presets only when it's restarted
  const waitingForRestart = $derived(
    !!listing &&
      !listing.managed &&
      !listing.router_error &&
      listing.models.some((m) => m.installed && !m.in_router),
  )

  const pull = $derived(llama.pull)
  // an ended download's notice stays until it's dismissed
  let dismissed = $state('')
  const endedPull = $derived(
    pull && !isPulling(pull) && pull.phase !== 'done' && pull.id !== dismissed ? pull : null,
  )

  let adder = $state<AddLlamaModel>()
  let removeDialog = $state<HTMLDialogElement>()
  let removing = $state<LlamaModel | null>(null)
  let removeError = $state('')

  const kvNames = { f16: '', q8_0: '8-bit KV cache', q4_0: '4-bit KV cache' }

  function details(m: LlamaModel): string {
    return [
      m.facts.size_label,
      m.facts.quantization,
      nf(m.options.context) + ' context',
      kvNames[m.options.kv_cache],
      m.options.device === 'cpu' ? 'on the CPU' : '',
      m.facts.architecture,
    ]
      .filter(Boolean)
      .join(' · ')
  }

  /** The GPU can't map all of a model meant to run on it. */
  const tooBigForGpu = (m: LlamaModel) =>
    m.options.device === 'gpu' && listing?.gpu_memory != null && m.size > listing.gpu_memory

  /** Whether a card's own memory, beside the machine's, is what the GPU has. */
  const ownMemory = $derived(!!listing?.gpu_own_memory)

  /** Whether a model already keeps part of itself in system memory, by its extra arguments. */
  const keepsSomeInRam = (m: LlamaModel) =>
    /(^|\s)(--cpu-moe|-cmoe|--n-cpu-moe|-ncmoe|--override-tensor|-ot)\b/.test(m.options.extra_args)

  const huggingFace = (repo: string) => 'https://huggingface.co/' + repo

  function folderOf(m: LlamaModel): string {
    const path = m.files[0]?.path ?? ''
    return path.slice(0, path.lastIndexOf('/')) || '/'
  }

  const has = (m: LlamaModel, role: 'projector' | 'draft') => m.files.some((f) => f.role === role)

  const usable = (id: string) => engine.online && engine.models.some((m) => m.id === id)

  function use(id: string) {
    if (id !== settings.model) mascotAct('flap')
    settings.model = id
    go('chat')
  }

  function askRemove(m: LlamaModel) {
    removing = m
    removeError = ''
    removeDialog?.showModal()
  }

  async function confirmRemove() {
    if (!removing || llama.working) return
    removeError = ''
    try {
      await removeModel(removing.id)
      removeDialog?.close()
    } catch (e) {
      removeError = e instanceof Error ? e.message : String(e)
    }
  }

  function routerModelDetails(m: Model): string {
    const parts = []
    if (m.context_length) parts.push(nf(m.context_length) + ' context')
    if (m.input_modalities?.includes('image')) parts.push('reads images')
    return parts.join(' · ')
  }

  onMount(() => void loadLlama())

  /** what a listed model's row says of its reasoning levels, as Nektar worked them out */
  const levelsOf = (id: string) => levelsSaid(engine.models.find((m) => m.id === id)?.reasoning)
</script>

<section class="llama" aria-label="llama.cpp models">
  <div class="facts model-storage">
    {#if listing}
      <span><b>{nf(listing.models.length)}</b> registered</span>
      <span class="store" title="Nektar's models folder">
        <Icon name="disk" size="sm" /><code>{listing.store}</code>
      </span>
    {/if}
    <button class="sbtn add-model" disabled={llama.working} onclick={() => adder?.open()}>
      <Icon name="plus" size="sm" />Add a model
    </button>
    <button
      class="sbtn"
      aria-label="Refresh llama.cpp models"
      title="Refresh"
      disabled={llama.loading}
      onclick={() => loadLlama()}
    >
      <Icon name="retry" size="sm" />
    </button>
  </div>

  {#if pull && isPulling(pull)}
    {@const percent = pullPercent(pull)}
    <ul class="card mlist" aria-label="Download">
      <li class="mrow model-row">
        <span class="mrow__icon"><Icon name="download" size="sm" /></span>
        <div class="model-identity">
          <div class="mrow__name">{pull.model}</div>
          <div class="mrow__sub">
            Hugging Face · <a href={huggingFace(pull.repo)} target="_blank" rel="noreferrer"
              >{pull.repo}</a
            >{#if pull.file}&nbsp;· {pull.file}{/if}
          </div>
        </div>
        <div class="mrow__tags"></div>
        <div class="mrow__size">{byteSize(pull.bytes_total)}</div>
        <div class="mrow__act model-actions">
          <div class="pull-row">
            <!-- the size column beside it has the total -->
            <span class="sub pull-text" title="{byteSize(pull.bytes_done)} of {byteSize(pull.bytes_total)}">
              {#if pull.phase === 'cancelling'}Stopping…
              {:else if pull.phase === 'verifying'}Checking {pull.file ?? 'the files'}…
              {:else if percent === null}Downloading…
              {:else}{percent}% · {byteSize(pull.bytes_done)}
              {/if}
            </span>
            <progress aria-label={'Downloading ' + pull.model} max="100" value={percent ?? undefined}
            ></progress>
          </div>
          {#if pull.phase !== 'cancelling'}
            <button class="sbtn" aria-label={'Stop ' + pull.model} onclick={() => stopDownload(pull.id)}>
              Stop
            </button>
          {/if}
        </div>
      </li>
    </ul>
  {:else if endedPull}
    <div class="notice pull-ended" role={endedPull.phase === 'failed' ? 'alert' : 'status'}>
      <span>
        {#if endedPull.phase === 'failed'}
          <strong>Download failed · {endedPull.model}</strong>
          <span class="pull-message">{endedPull.message}</span>
        {:else}
          Download stopped · {endedPull.model}. The files downloaded so far are kept: download it
          again to go on.
        {/if}
      </span>
      <button class="sbtn" onclick={() => (dismissed = endedPull.id)}>Dismiss</button>
    </div>
  {/if}
  {#if llama.pullError}<p class="notice" role="alert">{llama.pullError}</p>{/if}

  {#if llama.error}
    <p class="notice" role="alert">{llama.error}</p>
  {:else if !listing}
    <p class="notice" role="status">Reading llama.cpp's models…</p>
  {:else}
    {#if listing.router_error}
      <p class="notice" role="status">
        {listing.router_error}
        {#if listing.managed}<a href="#settings">Open Settings</a>{/if}
      </p>
    {/if}
    {#if waitingForRestart || (!listing.managed && !listing.presets_current && listing.models.length)}
      <div class="notice restart" role="status">
        llama-server reads its models when it starts. Restart it with Nektar's presets to run the
        models added since:
        <code>llama-server --models-preset {listing.presets} --models-max 1 --no-models-autoload</code>
      </div>
    {/if}

    {#if !listing.models.length}
      <p class="notice">
        No llama.cpp models yet. Download one from Hugging Face, or add a GGUF model from this
        computer.
      </p>
    {:else}
      <ul class="card mlist">
        {#each listing.models as m (m.id)}
          <li class="mrow model-row">
            <span class="mrow__icon"><Icon name="cube" size="sm" /></span>
            <div class="model-identity">
              <div class="mrow__name" title={m.id}>{m.name}</div>
              <div class="mrow__sub">{details(m)}</div>
              <div class="mrow__sub" title={m.files.map((f) => f.path).join('\n')}>
                {#if m.source.kind === 'huggingface'}
                  Hugging Face ·
                  <a href={huggingFace(m.source.repo)} target="_blank" rel="noreferrer">
                    {m.source.repo}
                  </a>
                {:else}
                  Local files · {folderOf(m)}
                {/if}
              </div>
            </div>
            <div class="mrow__tags">
              {#if has(m, 'projector')}<span class="badge badge--plain">Reads images</span>{/if}
              {#if levelsOf(m.id)}<span class="badge badge--plain">{levelsOf(m.id)}</span>
              {:else if m.facts.thinks}<span class="badge badge--plain">Reasons</span>{/if}
              {#if m.facts.experts}<span class="badge badge--plain">MoE</span>{/if}
              {#if has(m, 'draft') || m.facts.drafter}
                <span class="badge badge--plain" title={m.options.speculative ? 'Speculative decoding is on' : 'Turn speculative decoding on in its run options'}>
                  {m.options.speculative ? 'Drafting' : 'Draft'}
                </span>
              {/if}
            </div>
            <div class="mrow__size">{byteSize(m.size)}</div>
            <div class="mrow__act model-actions">
              {#if m.id === settings.model}<span class="badge badge--accent">In use</span>{/if}
              {#if m.loaded}<span class="badge badge--info">Loaded</span>{/if}
              {#if !m.installed}
                <span class="sub">Files missing</span>
              {:else if !m.in_router && !listing.router_error && !listing.managed}
                <span class="sub">Restart llama-server to use it</span>
              {:else if usable(m.id)}
                <button class="sbtn" aria-label={'Use ' + m.name} onclick={() => use(m.id)}>Use</button>
              {/if}
              <button
                class="sbtn"
                aria-label={'Remove ' + m.name}
                disabled={llama.working}
                onclick={() => askRemove(m)}
              >
                Remove
              </button>
            </div>
            {#if !m.installed}
              <p class="notice pull-result--row" role="status">
                Not found: {m.missing.join(', ')}
              </p>
            {:else if tooBigForGpu(m) && ownMemory}
              {#if !keepsSomeInRam(m)}
                <p class="notice pull-result--row gpu-too-small" role="status">
                  Its files are {byteSize(m.size)}, more than the GPU's own {byteSize(
                    listing.gpu_memory ?? 0,
                  )}. Keep part of it in system memory: for a mixture-of-experts model, add
                  <code>--cpu-moe</code> to its extra arguments, or <code>--n-cpu-moe N</code> to keep
                  the experts of N layers there.
                </p>
              {/if}
            {:else if tooBigForGpu(m)}
              <p class="notice pull-result--row gpu-too-small" role="status">
                Its files are {byteSize(m.size)}, more than the {byteSize(listing.gpu_memory ?? 0)} the
                GPU can map. Run it on the CPU in its run options, or let the GPU map more memory
                (see the README).
              </p>
            {/if}
            <LlamaRunOptions model={m} />
          </li>
        {/each}
      </ul>
    {/if}

    {#if listing.router_models.length}
      <section aria-label="llama-server's own models">
        <h2 class="sectlabel">From llama-server's own presets</h2>
        <ul class="card mlist">
          {#each listing.router_models as m (m.id)}
            <li class="mrow model-row">
              <span class="mrow__icon"><Icon name="cube" size="sm" /></span>
              <div class="model-identity">
                <div class="mrow__name" title={m.id}>{pretty(m.id)}</div>
                <div class="mrow__sub">{routerModelDetails(m)}</div>
              </div>
              <div class="mrow__tags"></div>
              <div class="mrow__size"></div>
              <div class="mrow__act model-actions">
                {#if m.id === settings.model}<span class="badge badge--accent">In use</span>{/if}
                {#if m.loaded}<span class="badge badge--info">Loaded</span>{/if}
                {#if usable(m.id)}
                  <button class="sbtn" aria-label={'Use ' + pretty(m.id)} onclick={() => use(m.id)}>
                    Use
                  </button>
                {/if}
              </div>
            </li>
          {/each}
        </ul>
      </section>
    {/if}
  {/if}
</section>

<AddLlamaModel bind:this={adder} onadded={() => {}} />

<dialog
  class="card remove-dialog"
  aria-labelledby="remove-llama-title"
  bind:this={removeDialog}
  oncancel={(e) => {
    if (llama.working) e.preventDefault()
  }}
  onclose={() => (removing = null)}
>
  <h2 class="h2" id="remove-llama-title">Remove {removing?.name}?</h2>
  {#if removing}
    {#if removing.source.kind === 'huggingface'}
      <p>Nektar deletes its downloaded files, {byteSize(removing.size)}, from {folderOf(removing)}.</p>
    {:else}
      <p>Nektar forgets this model. Its files stay where they are, in {folderOf(removing)}.</p>
    {/if}
    {#if removing.loaded}
      <p>llama-server has it in memory now; it is unloaded first.</p>
    {/if}
  {/if}
  {#if removeError}<p class="notice remove-error" role="alert">{removeError}</p>{/if}
  <div class="row remove-controls">
    <form method="dialog"><button class="sbtn" disabled={llama.working}>Cancel</button></form>
    <button class="sbtn remove-button" disabled={llama.working} onclick={confirmRemove}>
      {llama.working ? 'Removing…' : 'Remove model'}
    </button>
  </div>
</dialog>

<style>
  .llama {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }
  .store {
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .add-model {
    margin-left: auto;
  }
  .restart code {
    display: block;
    margin-top: 6px;
    overflow-wrap: anywhere;
  }
  .pull-row {
    display: grid;
    gap: 4px;
    flex: 1;
    min-width: 120px;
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
  .pull-ended {
    align-items: center;
    gap: 12px;
    overflow-wrap: anywhere;
  }
  .pull-ended > span {
    flex: 1;
  }
  .pull-message {
    white-space: pre-wrap;
  }
  .remove-dialog {
    max-width: min(460px, calc(100vw - 32px));
    color: var(--ink);
    overflow-wrap: anywhere;
  }
  .remove-dialog::backdrop {
    background: #0008;
  }
  .remove-controls {
    justify-content: flex-end;
  }
  .remove-button:not(:disabled) {
    color: var(--del);
  }
</style>
