<script lang="ts">
  // The files a skill carries, each with the user's description of it: what the model reads
  // with the skill, in place of the file itself.
  import { saveOriginal } from './export'
  import Icon from './Icon.svelte'
  import {
    addSkillFiles,
    describeSkillFile,
    MAX_FILE_DESCRIPTION,
    MAX_SKILL_FILES,
    removeSkillFile,
    type Skill,
  } from './skills.svelte'
  import { recognize, type Recognized } from './store-api'
  import { byteSize } from './util'

  /** `readonly`: a skill that comes with Nektar, its files to save and read only */
  let { skill, readonly = false }: { skill: Skill; readonly?: boolean } = $props()

  let picker = $state<HTMLInputElement>()
  /** the picker of a file's new version, and the name of the file it replaces */
  let replacer = $state<HTMLInputElement>()
  let replacing = $state<string | null>(null)
  let adding = $state(false)
  let problem = $state<string | null>(null)
  /** the file whose × was clicked, asking before it goes */
  let removing = $state<string | null>(null)
  let dragging = $state(false)
  /** what Nektar recognized in each file, by hash, asked for once a skill is shown */
  let recognized = $state<Record<string, Recognized>>({})

  // another skill shown: its own question and problem, if any, and what its files are, asked
  // again (ComfyUI may have changed since)
  $effect(() => {
    void skill.id
    removing = null
    problem = null
    recognized = {}
  })

  $effect(() => {
    for (const { hash } of skill.files) {
      if (hash in recognized) continue
      recognized[hash] = {}
      recognize(hash)
        .then((answer) => (recognized[hash] = answer))
        .catch(() => {})
    }
  })

  async function add(files: File[], as?: string) {
    if (!files.length) return
    adding = true
    problem = await addSkillFiles(skill, files, as)
    adding = false
  }

  function replace(name: string) {
    replacing = name
    replacer?.click()
  }

  function pickedVersion(e: Event & { currentTarget: HTMLInputElement }) {
    const files = [...(e.currentTarget.files ?? [])]
    e.currentTarget.value = ''
    if (replacing) void add(files, replacing)
    replacing = null
  }

  function picked(e: Event & { currentTarget: HTMLInputElement }) {
    const files = [...(e.currentTarget.files ?? [])]
    e.currentTarget.value = ''
    void add(files)
  }

  function dropped(e: DragEvent) {
    e.preventDefault()
    dragging = false
    void add([...(e.dataTransfer?.files ?? [])])
  }

  function remove(name: string) {
    removeSkillFile(skill, name)
    removing = null
  }
</script>

<section
  class="field skill-files"
  class:dragging
  aria-label="Files"
  ondragover={(e) => {
    if (readonly || !e.dataTransfer?.types.includes('Files')) return
    e.preventDefault()
    dragging = true
  }}
  ondragleave={(e) => {
    if (!e.currentTarget.contains(e.relatedTarget as Node | null)) dragging = false
  }}
  ondrop={(e) => (readonly ? e.preventDefault() : dropped(e))}
>
  <span>Files <small>the model reads each file's name and description with the skill, not the file</small></span>

  {#each skill.files as f (f.name)}
    <div class="skill-file">
      <div class="skill-file__head">
        <button class="skill-file__name" title="Save {f.name}" aria-label="Save {f.name}" onclick={() => saveOriginal(f)}>
          <Icon name="download" size="xs" /><span>{f.name}</span>
        </button>
        <small>{byteSize(f.size)}</small>
        {#if readonly}
          <!-- nothing to change -->
        {:else if removing === f.name}
          <span class="skill-file__ask">Remove it?</span>
          <button class="sbtn skill-file__remove" onclick={() => remove(f.name)}>Remove</button>
          <button class="sbtn" onclick={() => (removing = null)}>Keep</button>
        {:else}
          <button
            class="btn-icon"
            aria-label={'Replace ' + f.name}
            title="Upload a new version: it keeps this name and description"
            disabled={adding}
            onclick={() => replace(f.name)}
          >
            <Icon name="upload" size="sm" />
          </button>
          <button class="btn-icon skill-file__remove" aria-label={'Remove ' + f.name} title="Remove" onclick={() => (removing = f.name)}>
            <Icon name="x" size="sm" />
          </button>
        {/if}
      </div>
      {#if recognized[f.hash]?.recognized}
        <p class="skill-file__recognized">{recognized[f.hash]!.recognized}</p>
      {:else if recognized[f.hash]?.warning}
        <p class="skill-file__recognized skill-file__warning" role="alert">{recognized[f.hash]!.warning}</p>
      {/if}
      <textarea
        class="area skill-file__description"
        rows="3"
        maxlength={MAX_FILE_DESCRIPTION}
        aria-label={'What ' + f.name + ' is'}
        placeholder="What this file is and how to use it. For a workflow: what each slot means and good values for it. Types and limits are filled in from ComfyUI."
        value={f.description}
        {readonly}
        oninput={(e) => describeSkillFile(skill, f, e.currentTarget.value)}
      ></textarea>
    </div>
  {/each}

  {#if !readonly}
    <div class="skill-files__add">
      <button class="sbtn" disabled={adding || skill.files.length >= MAX_SKILL_FILES} onclick={() => picker?.click()}>
        <Icon name="plus" size="sm" />{adding ? 'Adding…' : 'Add file'}
      </button>
      {#if !skill.files.length}
        <small>or drop files here: a workflow, a word list, a template…</small>
      {:else}
        <small>a file named as one here replaces it, keeping its description</small>
      {/if}
      <input type="file" multiple hidden bind:this={picker} onchange={picked} />
      <input type="file" hidden bind:this={replacer} onchange={pickedVersion} />
    </div>
  {/if}
  {#if problem}
    <p class="sub skill-files__problem" role="alert">{problem}</p>
  {/if}
</section>
