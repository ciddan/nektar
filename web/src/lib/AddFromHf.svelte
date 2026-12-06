<script lang="ts">
  // "Add a model" from Hugging Face: look up a repository, pick a quantization of its model,
  // and optionally its projector and a draft. The total shows against the memory the model can
  // use and the disk it goes on. Nektar downloads the files into its models folder; the Models
  // view shows the download's progress.
  import type { HfFile, HfQuantization, HfRepo } from './api'
  import * as api from './api'
  import { download } from './llama-models.svelte'
  import { byteSize } from './util'

  /** Called once the download has started, or to close without one. */
  let { onclose }: { onclose: () => void } = $props()

  let given = $state('')
  let repo = $state<HfRepo | null>(null)
  let looking = $state(false)
  let starting = $state(false)
  let error = $state('')

  let label = $state('')
  let projectorPath = $state('')
  let draftPath = $state('')
  let id = $state('')
  let name = $state('')
  // the id follows the chosen quantization until it's edited
  let idEdited = $state(false)

  const quantization = $derived(repo?.quantizations.find((q) => q.label === label) ?? null)
  const projector = $derived(repo?.projectors.find((f) => f.path === projectorPath) ?? null)
  const draft = $derived(repo?.drafts.find((f) => f.path === draftPath) ?? null)
  const total = $derived(
    (quantization?.size ?? 0) + (projector?.size ?? 0) + (draft?.size ?? 0),
  )
  /** What the model has to fit in: what the GPU can map, else the machine's memory. */
  const room = $derived(
    repo?.gpu_memory != null
      ? { bytes: repo.gpu_memory, what: 'the GPU can map' }
      : repo?.ram != null
        ? { bytes: repo.ram, what: 'this computer has' }
        : null,
  )
  /** Under this much left over, the context and the rest of the system get little. */
  const LITTLE = 2e9
  const fits = (size: number) => !room || size + LITTLE <= room.bytes
  const diskShort = $derived(repo?.disk_free != null && total > repo.disk_free)

  async function lookUp(e: SubmitEvent) {
    e.preventDefault()
    if (!given.trim()) return
    looking = true
    error = ''
    try {
      repo = await api.hfRepo(given.trim())
      preselect(repo)
    } catch (failure) {
      repo = null
      error = failure instanceof Error ? failure.message : String(failure)
    } finally {
      looking = false
    }
  }

  /** The likely picks: the largest quantization that leaves room, and a 16-bit projector. */
  function preselect(found: HfRepo) {
    const roomy = found.quantizations.filter((q) => fits(q.size))
    choose((roomy.at(-1) ?? found.quantizations[0])?.label ?? '')
    const projectors = found.projectors
    const preferred =
      projectors.find((f) => /bf16/i.test(f.path)) ??
      projectors.find((f) => /f16/i.test(f.path)) ??
      projectors[0]
    projectorPath = preferred?.path ?? ''
    draftPath = ''
    idEdited = false
    choose(label)
  }

  function choose(next: string) {
    label = next
    if (!idEdited && repo) id = idFor(repo.suggested_id, next)
  }

  /** An id from the repository's and the quantization's names, as the server allows. */
  function idFor(base: string, quant: string): string {
    const suffix = quant.toLowerCase().replace(/[^a-z0-9._-]+/g, '-')
    return `${base}-${suffix}`.replace(/-+/g, '-').replace(/^[^a-z0-9]+|[^a-z0-9]+$/g, '').slice(0, 64)
  }

  const fileName = (file: HfFile) => file.path.split('/').pop() ?? file.path

  function describe(q: HfQuantization): string {
    const parts = q.files.length > 1 ? ` · ${q.files.length} parts` : ''
    return `${q.label} · ${byteSize(q.size)}${parts}`
  }

  async function start(e: SubmitEvent) {
    e.preventDefault()
    if (!repo || !quantization || starting) return
    starting = true
    error = ''
    try {
      await download({
        repo: repo.repo,
        revision: repo.revision,
        id: id.trim(),
        name: name.trim() || undefined,
        model: quantization.files.map((f) => f.path),
        projector: projectorPath || undefined,
        draft: draftPath || undefined,
      })
      repo = null
      given = ''
      onclose()
    } catch (failure) {
      error = failure instanceof Error ? failure.message : String(failure)
    } finally {
      starting = false
    }
  }
</script>

<form class="repo-row" onsubmit={lookUp}>
  <div class="field grow">
    <label for="hf-repo">Repository <small>on Hugging Face</small></label>
    <input
      id="hf-repo"
      class="input"
      type="text"
      placeholder="unsloth/gemma-4-26B-A4B-it-GGUF, or its address"
      spellcheck="false"
      bind:value={given}
    />
  </div>
  <button class="sbtn" disabled={looking || !given.trim()}>
    {looking ? 'Looking…' : 'Look up'}
  </button>
</form>

{#if repo}
  <form class="hf-form" onsubmit={start}>
    <p class="sub">
      <a href="https://huggingface.co/{repo.repo}" target="_blank" rel="noreferrer">{repo.repo}</a>
      at commit <code>{repo.revision.slice(0, 7)}</code>
    </p>

    <div class="field">
      <label for="hf-quant">Quantization <small>smaller ones lose more</small></label>
      <select
        id="hf-quant"
        class="select"
        value={label}
        onchange={(e) => choose(e.currentTarget.value)}
      >
        {#each repo.quantizations as q (q.label)}
          <option value={q.label}>{describe(q)}{fits(q.size) ? '' : ' · too big'}</option>
        {/each}
      </select>
    </div>

    <div class="field">
      <label for="hf-projector">Projector <small>to read pictures</small></label>
      <select id="hf-projector" class="select" bind:value={projectorPath}>
        <option value="">None</option>
        {#each repo.projectors as file (file.path)}
          <option value={file.path}>{fileName(file)} · {byteSize(file.size)}</option>
        {/each}
      </select>
    </div>

    <div class="field">
      <label for="hf-draft">Draft model <small>for speculative decoding</small></label>
      <select id="hf-draft" class="select" bind:value={draftPath}>
        <option value="">None</option>
        {#each repo.drafts as file (file.path)}
          <option value={file.path}>{file.path} · {byteSize(file.size)}</option>
        {/each}
      </select>
    </div>

    <div class="grid2">
      <div class="field">
        <label for="hf-id">Name in the API</label>
        <input
          id="hf-id"
          class="input"
          type="text"
          bind:value={id}
          oninput={() => (idEdited = true)}
          spellcheck="false"
          required
        />
      </div>
      <div class="field">
        <label for="hf-name">Name shown</label>
        <input
          id="hf-name"
          class="input"
          type="text"
          placeholder="the model's own"
          bind:value={name}
        />
      </div>
    </div>

    <p class="sub fit" class:warn={!fits(total)} role="status">
      {byteSize(total)} to download.
      {#if room}
        {#if total > room.bytes}
          That's more than the {byteSize(room.bytes)} {room.what}: it won't run there. Choose a
          smaller quantization.
        {:else if !fits(total)}
          Of the {byteSize(room.bytes)} {room.what}, it leaves {byteSize(room.bytes - total)}, little
          for its context.
        {:else}
          Of the {byteSize(room.bytes)} {room.what}, it leaves {byteSize(room.bytes - total)} for its
          context and the rest.
        {/if}
      {/if}
      {#if repo.disk_free != null}
        The models folder's disk has {byteSize(repo.disk_free)} free.
      {/if}
    </p>

    {#if error}<p class="notice add-error" role="alert">{error}</p>{/if}

    <div class="row add-controls">
      <button type="button" class="sbtn" disabled={starting} onclick={onclose}>Cancel</button>
      <button class="sbtn add-button" disabled={!quantization || !id.trim() || starting || diskShort}>
        {starting ? 'Starting…' : 'Download'}
      </button>
    </div>
  </form>
{:else}
  {#if error}<p class="notice add-error" role="alert">{error}</p>{/if}
  <div class="row add-controls">
    <button type="button" class="sbtn" onclick={onclose}>Close</button>
  </div>
{/if}

<style>
  .repo-row {
    display: flex;
    align-items: flex-end;
    gap: 8px;
    margin: 14px 0;
  }
  .grow {
    flex: 1 1 0;
    min-width: 0;
  }
  .hf-form {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }
  .fit.warn {
    color: var(--warn, var(--del));
  }
  .add-error {
    white-space: pre-wrap;
  }
  .add-controls {
    justify-content: flex-end;
    gap: 8px;
  }
</style>
