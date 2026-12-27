<script lang="ts">
  // What a training made: its checkpoints side by side, each with the pictures made with it, so
  // that the same prompt is in one row. Each LoRA can be saved, or put into ComfyUI, and those not
  // kept deleted.
  import { deleteTrainingFiles, trainingFilePath, trainingFiles } from './api'
  import Icon from './Icon.svelte'
  import Lightbox from './Lightbox.svelte'
  import { runpod } from './runpod.svelte'
  import SaveToComfy from './SaveToComfy.svelte'
  import type { TrainingFile, TrainingFiles } from './server-types'
  import { type Checkpoint, checkpoints, promptOf, toDelete, totalSize } from './training-files'
  import { byteSize } from './util'

  let {
    id,
    name,
    only,
  }: {
    id: string
    name: string
    /** the one checkpoint to show, with nothing to choose from */
    only?: { run: number; step: number }
  } = $props()

  let made = $state<TrainingFiles | null>(null)
  let kept = $state<string[]>([])
  let confirming = $state(false)
  let busy = $state(false)
  let problem = $state('')
  /** the form that saves to ComfyUI is open */
  let saving = $state(false)
  let notices = $state<string[]>([])
  /** the picture shown larger, by its place among all */
  let shown = $state(0)
  let showing = $state(false)

  /** changes as files come and go */
  const bytes = $derived(runpod.trainings.find((t) => t.id === id)?.bytes)
  const every = $derived(checkpoints(made?.files ?? []))
  const all = $derived(only ? every.filter((c) => c.run === only.run && c.step === only.step) : every)
  const hasLora = (c: Checkpoint): c is Checkpoint & { lora: TrainingFile } => !!c.lora
  const loras = $derived(all.filter(hasLora))
  const runs = $derived(new Set(every.map((c) => c.run)).size)
  const optimizer = $derived(made?.files.find((file) => file.kind === 'optimizer'))
  const keep = $derived(new Set(kept.filter((key) => all.some((c) => c.key === key))))
  const others = $derived(toDelete(made?.files ?? [], keep))
  const otherLoras = $derived(others.filter((file) => file.kind === 'lora').length)
  /** what goes to ComfyUI: the LoRAs ticked, or the only one there is */
  const chosen = $derived(loras.length === 1 ? loras : loras.filter((c) => keep.has(c.key)))
  const pictures = $derived(all.flatMap((c) => c.samples))

  $effect(() => {
    void bytes
    trainingFiles(id)
      .then((files) => {
        made = files
        problem = ''
      })
      .catch((e) => (problem = e instanceof Error ? e.message : String(e)))
  })

  const nameOf = ({ step, run }: { step: number; run: number }) =>
    (step ? `Step ${step.toLocaleString('en-US')}` : 'Before') + (runs > 1 ? `, try ${run}` : '')
  const path = (file: TrainingFile) => trainingFilePath(id, file.run, file.name)
  const promptText = (file: TrainingFile) => made?.prompts[promptOf(file.name)] ?? ''

  function show(file: TrainingFile) {
    shown = pictures.indexOf(file)
    showing = true
  }

  async function deleteOthers() {
    confirming = false
    busy = true
    problem = ''
    try {
      runpod.trainings = await deleteTrainingFiles(id, others)
      made = await trainingFiles(id)
    } catch (e) {
      problem = e instanceof Error ? e.message : String(e)
    }
    busy = false
  }
</script>

{#if all.length}
  <div class="made" role="group" aria-label="What {name} made">
    <div class="made__steps">
      {#each all as one (one.key)}
        <section class="made__step" class:is-only={!!only} class:is-kept={keep.has(one.key)} aria-label={nameOf(one)}>
          <div class="made__head">
            {#if one.step && !only}
              <label
                ><input type="checkbox" bind:group={kept} value={one.key} aria-label="Keep {nameOf(one)}" /><b
                  >{nameOf(one)}</b
                ></label
              >
            {:else}
              <b>{nameOf(one)}</b>
            {/if}
            {#if one.lora}
              <a
                class="made__save"
                href="{path(one.lora)}?save=true"
                download={one.lora.name}
                aria-label="Save the LoRA of {nameOf(one).toLowerCase()}"
                ><Icon name="download" size="xs" />{byteSize(one.lora.size)}</a
              >
            {:else}
              <span class="sub">{one.step ? 'pictures only' : 'without the LoRA'}</span>
            {/if}
          </div>
          {#each one.samples as sample (sample.name)}
            <button
              class="made__sample"
              title={promptText(sample)}
              aria-label="{nameOf(one)}: {promptText(sample) || 'sample'}"
              onclick={() => show(sample)}><img src={path(sample)} alt="" loading="lazy" /></button
            >
          {/each}
          <!-- under the pictures, which stay in their rows -->
          {#if one.lora?.comfy}<span class="sub" title={one.lora.comfy}>in ComfyUI</span>{/if}
        </section>
      {/each}
    </div>
    {#if optimizer && !only}
      <p class="sub">
        The optimizer's state:
        <a class="made__save" href="{path(optimizer)}?save=true" download={optimizer.name}
          ><Icon name="download" size="xs" />{byteSize(optimizer.size)}</a
        >
      </p>
    {/if}
    {#each notices as notice (notice)}<p class="sub" role="status">{notice}</p>{/each}
    {#if saving && chosen.length}
      <SaveToComfy
        {id}
        {name}
        {chosen}
        {all}
        {nameOf}
        {promptText}
        onsaved={(files, notice) => {
          made = files
          if (notice) notices.push(notice)
        }}
        onclose={() => (saving = false)}
      />
    {:else if confirming}
      <div class="row made__confirm">
        <span class="sub">
          Delete {keep.size ? 'all but what is ticked' : `all that ${name} made`}? {byteSize(totalSize(others))}, and
          there is no other copy.
        </span>
        <button class="sbtn" onclick={deleteOthers}>Delete</button>
        <button class="sbtn" onclick={() => (confirming = false)}>Cancel</button>
      </div>
    {:else}
      <div class="row made__confirm">
        {#if loras.length}
          <button
            class="sbtn"
            disabled={busy || !chosen.length}
            onclick={() => {
              notices = []
              saving = true
            }}
          >
            {chosen.length && chosen.every((c) => c.lora.comfy) ? 'Change the preview…' : 'Save to ComfyUI…'}
          </button>
        {/if}
        {#if others.length && !only}
          <button class="sbtn" disabled={busy} onclick={() => (confirming = true)}>
            {#if !keep.size}
              Delete all…
            {:else if otherLoras}
              Delete the other {otherLoras === 1 ? 'one' : otherLoras}…
            {:else}
              Delete the other pictures…
            {/if}
          </button>
        {/if}
        {#if !keep.size && loras.length > 1}
          <span class="sub">Tick those to keep: to save them to ComfyUI, or to delete the others.</span>
        {/if}
      </div>
    {/if}
  </div>
{/if}
{#if problem}<p class="problem" role="alert">{problem}</p>{/if}

{#if showing && pictures.length}
  <Lightbox
    images={pictures.map(path)}
    pathOf={(at) => at}
    bind:index={shown}
    details={pictures.map((file) => ({
      caption: [nameOf(file), promptText(file)].filter(Boolean).join(' · '),
    }))}
    onclose={() => (showing = false)}
  />
{/if}

<style>
  .made {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 8px;
    color: var(--ink);
  }
  .made p,
  .problem {
    margin: 0;
  }
  /* as many as there are, side by side: past the width, they scroll */
  .made__steps {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    overflow-x: auto;
    padding-bottom: 4px;
  }
  .made__step {
    display: flex;
    flex: 1 0 132px;
    flex-direction: column;
    gap: 6px;
    max-width: 200px;
    padding: 6px;
    border: 1px solid var(--line);
    border-radius: 8px;
  }
  /* the only one: its pictures side by side */
  .made__step.is-only {
    display: grid;
    flex: 1 1 0;
    min-width: 0;
    grid-template-columns: repeat(auto-fill, minmax(120px, 1fr));
    max-width: 640px;
  }
  .made__step.is-only > .made__head {
    grid-column: 1 / -1;
  }
  .made__step.is-kept {
    border-color: var(--accent);
  }
  .made__head {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  /* two lines of one height, for the pictures of a prompt to be in one row */
  .made__head > * {
    margin: 0;
    height: 20px;
    line-height: 20px;
    white-space: nowrap;
  }
  .made__head label {
    display: flex;
    align-items: center;
    gap: 6px;
    cursor: pointer;
  }
  .made__head input {
    margin: 0;
    accent-color: var(--accent);
  }
  .made__save {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    color: var(--accent-text);
    text-decoration: none;
  }
  .made__save:hover {
    text-decoration: underline;
  }
  .made__sample {
    display: block;
    padding: 0;
    border: 0;
    border-radius: 5px;
    background: var(--line);
    cursor: zoom-in;
    overflow: hidden;
  }
  .made__sample img {
    display: block;
    width: 100%;
    min-height: 40px;
  }
  .made__confirm {
    flex-wrap: wrap;
  }
</style>
