<script lang="ts">
  // Puts checkpoints of a trained LoRA into ComfyUI, each under a name and with one of the
  // training's pictures as its preview; or gives those that are there already another preview.
  import { changeComfyPreview, loraPlaces, saveToComfy, trainingFilePath } from './api'
  import LoraFolder from './LoraFolder.svelte'
  import type { LoraPlaces, TrainingFile, TrainingFiles } from './server-types'
  import { type Checkpoint, comfyName, previewsFor } from './training-files'

  let {
    id,
    name,
    chosen,
    all,
    nameOf,
    promptText,
    onsaved,
    onclose,
  }: {
    id: string
    name: string
    /** the checkpoints to save, which have a LoRA */
    chosen: (Checkpoint & { lora: TrainingFile })[]
    all: Checkpoint[]
    nameOf: (one: Checkpoint) => string
    promptText: (sample: TrainingFile) => string
    onsaved: (made: TrainingFiles, notice: string | null) => void
    onclose: () => void
  } = $props()

  const uid = $props.id()
  let places = $state<LoraPlaces | null>(null)
  let root = $state('')
  let folder = $state('')
  /** the names typed in, by checkpoint: the others go by the training's */
  let names = $state<Record<string, string>>({})
  /** the previews chosen, by checkpoint: '' for none */
  let previews = $state<Record<string, string>>({})
  let busy = $state(false)
  let problem = $state('')
  let said = $state('')

  const toSave = $derived(chosen.filter((one) => !one.lora.comfy))
  /** once there is nothing to save */
  const there = $derived(toSave.length ? [] : chosen)
  const pathOf = (file: TrainingFile) => trainingFilePath(id, file.run, file.name)
  const nameFor = (one: Checkpoint) => names[one.key] ?? comfyName(name, one, toSave.length)
  const keyOf = (file: TrainingFile) => `${file.run}/${file.name}`

  /** the picture chosen for a checkpoint: its own first one to begin with */
  function previewOf(one: Checkpoint): TrainingFile | undefined {
    const key = previews[one.key]
    if (key === undefined) return one.samples[0]
    return previewsFor(one, all).find((file) => keyOf(file) === key)
  }

  loraPlaces()
    .then((found) => {
      places = found
      root = found.roots[0] ?? ''
      folder = found.folder
      problem = found.problem ?? ''
    })
    .catch((e) => (problem = e instanceof Error ? e.message : String(e)))

  const picked = (file: TrainingFile | undefined) => (file ? { run: file.run, name: file.name } : null)

  async function save() {
    busy = true
    problem = said = ''
    let saving = ''
    try {
      // all of them as they are now: the list gets shorter as they are saved
      const asked = toSave.map((one) => ({
        run: one.run,
        name: one.lora.name,
        as: nameFor(one).trim(),
        root,
        folder: folder.trim().replace(/^\/+|\/+$/g, ''),
        preview: picked(previewOf(one)),
      }))
      for (const one of asked) {
        saving = one.as
        const { notice, ...made } = await saveToComfy(id, one)
        onsaved(made, notice && `${one.as}: ${notice}`)
      }
      onclose()
    } catch (e) {
      problem = `${saving}: ${e instanceof Error ? e.message : String(e)}`
    }
    busy = false
  }

  async function changePreview(one: Checkpoint & { lora: TrainingFile }) {
    const preview = picked(previewOf(one))
    if (!preview) return
    busy = true
    problem = said = ''
    try {
      await changeComfyPreview(id, { run: one.run, name: one.lora.name, preview })
      said = `ComfyUI has the new preview of ${loraName(one.lora)}.`
    } catch (e) {
      problem = e instanceof Error ? e.message : String(e)
    }
    busy = false
  }

  const loraName = (file: TrainingFile) => (file.comfy ?? '').replace(/^.*\/|\.safetensors$/g, '')
</script>

{#snippet pictures(one: Checkpoint, none: boolean)}
  {@const chosenKey = previewOf(one)}
  <div class="previews" role="radiogroup" aria-label="Preview of {nameOf(one).toLowerCase()}">
    {#if none}
      <label class="preview preview--none" class:is-on={!chosenKey}>
        <input
          type="radio"
          name="{uid}-{one.key}"
          checked={!chosenKey}
          disabled={busy}
          onchange={() => (previews[one.key] = '')}
        />None</label
      >
    {/if}
    {#each previewsFor(one, all) as file (keyOf(file))}
      <label class="preview" class:is-on={chosenKey === file} title={promptText(file)}>
        <input
          type="radio"
          name="{uid}-{one.key}"
          aria-label="{nameOf(all.find((c) => c.samples.includes(file)) ?? one)}: {promptText(file) || 'sample'}"
          checked={chosenKey === file}
          disabled={busy}
          onchange={() => (previews[one.key] = keyOf(file))}
        />
        <img src={pathOf(file)} alt="" loading="lazy" />
      </label>
    {/each}
  </div>
{/snippet}

<div class="saving" role="group" aria-label="Save {name} to ComfyUI">
  {#each toSave as one (one.key)}
    <div class="field">
      <label for="{uid}-{one.key}">{nameOf(one)} <small>its name in ComfyUI, and its preview</small></label>
      <input
        id="{uid}-{one.key}"
        class="input"
        spellcheck="false"
        disabled={busy}
        value={nameFor(one)}
        oninput={(e) => (names[one.key] = e.currentTarget.value)}
      />
      {@render pictures(one, true)}
    </div>
  {/each}
  {#each there as one (one.key)}
    <div class="field">
      <span>{nameOf(one)} <small title={one.lora.comfy}>in ComfyUI as {loraName(one.lora)}</small></span>
      {#if all.some((c) => c.samples.length)}
        {@render pictures(one, false)}
        <div>
          <button class="sbtn" disabled={busy || !previewOf(one)} onclick={() => changePreview(one)}
            >Use as its preview</button
          >
        </div>
      {/if}
    </div>
  {/each}
  {#if toSave.length && places}
    {#if places.roots.length > 1}
      <div class="field">
        <label for="{uid}-root">LoRAs folder <small>ComfyUI has more than one</small></label>
        <select id="{uid}-root" class="select" disabled={busy} bind:value={root}>
          {#each places.roots as one (one)}<option>{one}</option>{/each}
        </select>
      </div>
    {/if}
    <div class="field">
      <label for="{uid}-folder">Subfolder <small>one there is, or a new one</small></label>
      <LoraFolder id="{uid}-folder" bind:value={folder} folders={places.folders} disabled={busy} />
    </div>
  {/if}
  {#if problem}<p class="problem" role="alert">{problem}</p>{/if}
  {#if said}<p class="sub" role="status">{said}</p>{/if}
  <div class="row">
    {#if toSave.length}
      <button class="sbtn" disabled={busy || !places || !!places.problem} onclick={save}
        >{busy ? 'Saving…' : toSave.length > 1 ? `Save ${toSave.length} LoRAs` : 'Save'}</button
      >
    {/if}
    <button class="sbtn" disabled={busy} onclick={onclose}>{toSave.length ? 'Cancel' : 'Close'}</button>
  </div>
</div>

<style>
  .saving {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 12px;
    padding: 10px;
    border: 1px solid var(--line);
    border-radius: 8px;
  }
  .saving p {
    margin: 0;
  }
  .previews {
    display: flex;
    gap: 6px;
    overflow-x: auto;
    padding-bottom: 4px;
  }
  .preview {
    position: relative;
    flex: none;
    height: 72px;
    min-width: 48px;
    border: 2px solid var(--line);
    border-radius: 6px;
    overflow: hidden;
    cursor: pointer;
  }
  .preview.is-on {
    border-color: var(--accent);
  }
  .preview:focus-within {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
  .preview input {
    position: absolute;
    opacity: 0;
  }
  .preview img {
    display: block;
    height: 100%;
  }
  .preview--none {
    display: grid;
    place-items: center;
    padding: 0 10px;
    color: var(--ink);
  }
</style>
