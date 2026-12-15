<script lang="ts">
  // The files a document carries, each with what it is: pictures for a workflow's slots, a
  // reference sheet, notes. Changes here are part of the document's edit, saved with it.
  import type { DocumentFile } from '../doc-store.svelte'
  import { saveOriginal } from '../export'
  import Icon from '../Icon.svelte'
  import { MAX_FILE_DESCRIPTION } from '../skills.svelte'
  import { settings } from '../settings.svelte'
  import { uploadOriginal } from '../store-api'
  import { byteSize } from '../util'
  import { utf8Bytes } from '../json-doc'

  let { files }: { files: DocumentFile[] } = $props()

  let picker = $state<HTMLInputElement>()
  let adding = $state(false)
  let problem = $state<string | null>(null)
  let dragging = $state(false)
  /** the file whose × was clicked, asking before it goes */
  let removing = $state<string | null>(null)

  const most = $derived(settings.documentFiles)
  const largest = $derived(settings.documentFileMb << 20)

  const named = (name: string) => files.find((f) => f.name.toLowerCase() === name.toLowerCase())

  /** Why these files can't be added, or null when they can. A file named as one here replaces
   * it, keeping its description. */
  function refusal(added: File[]): string | null {
    let count = files.length
    for (const file of added) {
      if (file.name.startsWith('.') || [...file.name].length > 100 || utf8Bytes(file.name) > 200)
        return `${file.name} can't be added: a name can't start with a dot or be longer than 100 characters (200 bytes).`
      if (file.size === 0) return `${file.name} is empty.`
      if (file.size > largest)
        return `${file.name} is too large: Settings allow ${settings.documentFileMb} MB.`
      if (!named(file.name)) count++
    }
    return count > most ? `A document carries at most ${most} files, as Settings have it.` : null
  }

  async function add(added: File[]) {
    if (!added.length) return
    problem = refusal(added)
    if (problem) return
    adding = true
    // the files of the document the upload began on, should another be open when it ends
    const into = files
    try {
      const stored = await Promise.all(added.map(uploadOriginal))
      added.forEach((file, i) => {
        const { hash, mime, size } = stored[i]!
        const replaced = into.find((f) => f.name.toLowerCase() === file.name.toLowerCase())
        if (replaced) Object.assign(replaced, { hash, mime, size })
        else into.push({ hash, mime, size, name: file.name, description: '' })
      })
    } catch (error) {
      problem = `Couldn’t add the files. ${error instanceof Error ? error.message : ''}`.trim()
    }
    adding = false
  }

  function remove(name: string) {
    const at = files.findIndex((f) => f.name === name)
    if (at >= 0) files.splice(at, 1)
    removing = null
  }
</script>

<section
  class="field skill-files"
  class:dragging
  aria-label="Files"
  ondragover={(e) => {
    if (!e.dataTransfer?.types.includes('Files')) return
    e.preventDefault()
    dragging = true
  }}
  ondragleave={(e) => {
    if (!e.currentTarget.contains(e.relatedTarget as Node | null)) dragging = false
  }}
  ondrop={(e) => {
    e.preventDefault()
    dragging = false
    void add([...(e.dataTransfer?.files ?? [])])
  }}
>
  <span>Files <small>the model reads each file's name and description; its code and workflows get the file</small></span>
  {#each files as f (f.name)}
    <div class="skill-file">
      <div class="skill-file__head">
        <button class="skill-file__name" title="Save {f.name}" aria-label="Save {f.name}" onclick={() => saveOriginal(f)}>
          <Icon name="download" size="xs" /><span>{f.name}</span>
        </button>
        <small>{byteSize(f.size)}</small>
        {#if removing === f.name}
          <span class="skill-file__ask">Remove it?</span>
          <button class="sbtn skill-file__remove" onclick={() => remove(f.name)}>Remove</button>
          <button class="sbtn" onclick={() => (removing = null)}>Keep</button>
        {:else}
          <button class="btn-icon skill-file__remove" aria-label={'Remove ' + f.name} title="Remove" onclick={() => (removing = f.name)}>
            <Icon name="x" size="sm" />
          </button>
        {/if}
      </div>
      <textarea
        class="area area--short skill-file__description"
        rows="2"
        maxlength={MAX_FILE_DESCRIPTION}
        aria-label={'What ' + f.name + ' is'}
        placeholder="What this file is, and when to use it: a face to keep, the outfit's colours…"
        bind:value={f.description}
      ></textarea>
    </div>
  {/each}
  <div class="skill-files__add">
    <button class="sbtn" disabled={adding || files.length >= most} onclick={() => picker?.click()}>
      <Icon name="plus" size="sm" />{adding ? 'Adding…' : 'Add file'}
    </button>
    <small>{files.length ? 'a file named as one here replaces it' : 'or drop files here: reference pictures, notes…'}</small>
    <input
      type="file"
      multiple
      hidden
      aria-label="Files to add"
      bind:this={picker}
      onchange={(e) => {
        const picked = [...(e.currentTarget.files ?? [])]
        e.currentTarget.value = ''
        void add(picked)
      }}
    />
  </div>
  {#if problem}<p class="sub skill-files__problem" role="alert">{problem}</p>{/if}
</section>
