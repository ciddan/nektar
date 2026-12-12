<script lang="ts">
  // "Add a model" for llama.cpp: download one from Hugging Face (AddFromHf), or pick a GGUF model
  // on this computer, and optionally its projector (which lets it read pictures) and a draft
  // model. Nektar registers a model on this computer where it is, without copying it.
  import AddFromHf from './AddFromHf.svelte'
  import type { LlamaCandidate, LlamaFolder } from './api'
  import * as api from './api'
  import Icon from './Icon.svelte'
  import { addModel, llama } from './llama-models.svelte'
  import { byteSize, nf } from './util'

  let { onadded }: { onadded: (id: string) => void } = $props()

  let dialog = $state<HTMLDialogElement>()
  let tab = $state<'huggingface' | 'local'>('huggingface')
  let folder = $state<LlamaFolder | null>(null)
  let dirInput = $state('')
  let dirField = $state<HTMLInputElement>()
  let browsing = $state(false)
  let error = $state('')

  let modelPath = $state('')
  let projectorPath = $state('')
  let draftPath = $state('')
  let id = $state('')
  let name = $state('')
  // the id and name follow the chosen model until they are edited
  let idEdited = $state(false)
  let nameEdited = $state(false)

  const files = $derived(folder?.files.filter((f) => f.role) ?? [])
  const models = $derived(files.filter((f) => f.role !== 'projector'))
  const projectors = $derived(files.filter((f) => f.role === 'projector'))
  const drafts = $derived(files.filter((f) => f.role !== 'projector' && f.path !== modelPath))
  const chosen = $derived(files.find((f) => f.path === modelPath) ?? null)
  const unreadable = $derived(folder?.files.filter((f) => !f.role) ?? [])

  export function open() {
    error = ''
    dialog?.showModal()
    show(tab)
  }

  function show(next: typeof tab) {
    tab = next
    // the folder is read when it's first wanted
    if (tab === 'local' && !folder && !browsing) void browse()
  }

  // only the folder asked for last is shown, however the answers arrive
  let browseRequest = 0

  async function browse(dir?: string) {
    const request = ++browseRequest
    const typed = dirInput
    browsing = true
    error = ''
    try {
      const listed = await api.llamaFolder(dir)
      if (request !== browseRequest) return
      folder = listed
      // the folder as the server spelled it, unless another was typed meanwhile, or the field is
      // being typed in: the first reading, of the home folder, can land just as typing starts
      const typing = document.activeElement === dirField && dir !== typed
      if (dirInput === typed && !typing) dirInput = listed.dir
      preselect()
    } catch (e) {
      if (request === browseRequest) error = e instanceof Error ? e.message : String(e)
    } finally {
      if (request === browseRequest) browsing = false
    }
  }

  /** The folder's likely picks: its largest model, and its projector when it has just one. */
  function preselect() {
    const candidates = models.filter((f) => f.role === 'model')
    const largest = (candidates.length ? candidates : models).toSorted((a, b) => b.size - a.size)[0]
    choose(largest?.path ?? '')
    projectorPath = projectors.length === 1 ? projectors[0]!.path : ''
    draftPath = ''
  }

  function choose(path: string) {
    modelPath = path
    const file = files.find((f) => f.path === path)
    if (!idEdited) id = file?.suggested_id ?? ''
    if (!nameEdited) name = file?.facts.name ?? ''
    if (draftPath === path) draftPath = ''
  }

  function facts(file: LlamaCandidate): string {
    const trained = file.facts.context_length
    return [
      file.facts.size_label,
      file.facts.architecture,
      trained ? nf(trained) + ' trained context' : '',
      file.facts.experts ? `${file.facts.experts} experts` : '',
      file.facts.thinks ? 'can think' : '',
      file.parts?.length ? `${file.parts.length} parts` : '',
    ]
      .filter(Boolean)
      .join(' · ')
  }

  function describe(file: LlamaCandidate): string {
    const parts = [file.name, byteSize(file.size)]
    if (file.facts.quantization) parts.push(file.facts.quantization)
    return parts.join(' · ')
  }

  async function submit(e: SubmitEvent) {
    e.preventDefault()
    if (!modelPath || llama.working) return
    error = ''
    try {
      const { model } = await addModel({
        id: id.trim(),
        name: name.trim() || undefined,
        model: modelPath,
        projector: projectorPath || undefined,
        draft: draftPath || undefined,
      })
      dialog?.close()
      idEdited = false
      nameEdited = false
      onadded(model.id)
    } catch (failure) {
      error = failure instanceof Error ? failure.message : String(failure)
    }
  }
</script>

<dialog
  class="card add-dialog"
  aria-labelledby="add-llama-title"
  bind:this={dialog}
  oncancel={(e) => {
    if (llama.working) e.preventDefault()
  }}
>
  <h2 class="h2" id="add-llama-title">Add a llama.cpp model</h2>
  <div class="seg tabs" role="group" aria-label="From">
    <button aria-pressed={tab === 'huggingface'} onclick={() => show('huggingface')}>
      Hugging Face
    </button>
    <button aria-pressed={tab === 'local'} onclick={() => show('local')}>On this computer</button>
  </div>

  {#if tab === 'huggingface'}
    <p class="sub">
      Download a GGUF model from a repository on Hugging Face into Nektar's models folder.
    </p>
    <AddFromHf onclose={() => dialog?.close()} />
  {:else}
    <p class="sub">
      Pick a GGUF model on this computer. Nektar registers it where it is, without copying it.
    </p>

    <form
      class="folder-row"
      onsubmit={(e) => {
        e.preventDefault()
        void browse(dirInput)
      }}
    >
      <div class="field grow">
        <label for="llama-folder">Folder</label>
        <input
          id="llama-folder"
          class="input"
          type="text"
          bind:this={dirField}
          bind:value={dirInput}
          spellcheck="false"
        />
      </div>
      <button class="sbtn">Open</button>
    </form>

    {#if browsing && !folder}
      <p class="sub" role="status">Reading the folder…</p>
    {/if}
    {#if folder}
      <div class="subfolders" aria-label="Folders">
        {#if folder.parent}
          <button class="sbtn" onclick={() => browse(folder!.parent!)} aria-label="Up one folder">
            <Icon name="up" size="sm" />Up
          </button>
        {/if}
        {#each folder.dirs as dir (dir)}
          <button class="sbtn" onclick={() => browse(folder!.dir + '/' + dir)}>{dir}</button>
        {/each}
      </div>

      {#if !models.length}
        <p class="notice" role="status">No GGUF models in this folder.</p>
      {:else}
        <form class="add-form" onsubmit={submit}>
          <div class="field">
            <label for="llama-model">Model</label>
            <select
              id="llama-model"
              class="select"
              value={modelPath}
              onchange={(e) => choose(e.currentTarget.value)}
            >
              {#each models as file (file.path)}
                <option value={file.path}>{describe(file)}</option>
              {/each}
            </select>
            {#if chosen}
              <small class="facts-line">{facts(chosen)}</small>
            {/if}
          </div>

          <div class="field">
            <label for="llama-projector">Projector <small>to read pictures</small></label>
            <select id="llama-projector" class="select" bind:value={projectorPath}>
              <option value="">None</option>
              {#each projectors as file (file.path)}
                <option value={file.path}>{describe(file)}</option>
              {/each}
            </select>
          </div>

          <div class="field">
            <label for="llama-draft">Draft model <small>for speculative decoding</small></label>
            <select id="llama-draft" class="select" bind:value={draftPath}>
              <option value="">None</option>
              {#each drafts as file (file.path)}
                <option value={file.path}>{describe(file)}</option>
              {/each}
            </select>
          </div>

          <div class="grid2">
            <div class="field">
              <label for="llama-id">Name in the API</label>
              <input
                id="llama-id"
                class="input"
                type="text"
                bind:value={id}
                oninput={() => (idEdited = true)}
                spellcheck="false"
                required
              />
            </div>
            <div class="field">
              <label for="llama-name">Name shown</label>
              <input
                id="llama-name"
                class="input"
                type="text"
                bind:value={name}
                oninput={() => (nameEdited = true)}
              />
            </div>
          </div>

          {#if error}<p class="notice add-error" role="alert">{error}</p>{/if}

          <div class="row add-controls">
            <button type="button" class="sbtn" disabled={llama.working} onclick={() => dialog?.close()}>
              Cancel
            </button>
            <button class="sbtn add-button" disabled={!modelPath || !id.trim() || llama.working}>
              {llama.working ? 'Adding…' : 'Add model'}
            </button>
          </div>
        </form>
      {/if}

      {#if unreadable.length}
        <details class="sub unreadable">
          <summary>
            {unreadable.length}
            {unreadable.length === 1 ? 'file' : 'files'} that didn't read as GGUF
          </summary>
          <ul>
            {#each unreadable as file (file.path)}<li>{file.error}</li>{/each}
          </ul>
        </details>
      {/if}
    {/if}

    {#if error && !models.length}<p class="notice add-error" role="alert">{error}</p>{/if}
    {#if !models.length}
      <div class="row add-controls">
        <button type="button" class="sbtn" onclick={() => dialog?.close()}>Close</button>
      </div>
    {/if}
  {/if}
</dialog>

<style>
  .add-dialog {
    width: min(620px, calc(100vw - 32px));
    color: var(--ink);
    overflow-wrap: anywhere;
  }
  .add-dialog::backdrop {
    background: #0008;
  }
  .tabs {
    margin: 12px 0 4px;
  }
  .folder-row {
    display: flex;
    align-items: flex-end;
    gap: 8px;
    margin-top: 14px;
  }
  .grow {
    flex: 1 1 0;
    min-width: 0;
  }
  .subfolders {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin: 10px 0 16px;
  }
  .add-form {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }
  .add-error {
    white-space: pre-wrap;
  }
  .add-controls {
    justify-content: flex-end;
    gap: 8px;
  }
  .unreadable {
    margin-top: 12px;
  }
</style>
