<script lang="ts">
  // A memory being written or edited: its line, its details, and where it applies. In Settings'
  // list, and on the card of one that waits.
  import { onMount } from 'svelte'
  import { places } from '../memories.svelte'
  import type { MemoryText } from '../server-types'
  import { settings } from '../settings.svelte'
  import { errorMessage } from '../util'

  let {
    memory = { line: '', details: '', project_id: null },
    save,
    onsave,
    onclose,
  }: {
    memory?: MemoryText
    /** what the button that saves says */
    save: string
    /** saves it; a refusal, thrown, is shown here with what was written */
    onsave: (memory: MemoryText) => Promise<unknown>
    onclose: () => void
  } = $props()

  const id = $props.id()
  // svelte-ignore state_referenced_locally -- what it was when the editor opened
  let line = $state(memory.line)
  // svelte-ignore state_referenced_locally
  let details = $state(memory.details)
  // svelte-ignore state_referenced_locally
  let project = $state(memory.project_id)
  let busy = $state(false)
  let problem = $state<string | null>(null)
  let input = $state<HTMLInputElement>()

  onMount(() => input?.focus())

  async function submit(event: SubmitEvent) {
    event.preventDefault()
    busy = true
    problem = null
    try {
      await onsave({ line, details, project_id: project })
      onclose()
    } catch (error) {
      problem = `Couldn’t save it. ${errorMessage(error)}`.trim()
    }
    busy = false
  }
</script>

<form class="editor" onsubmit={submit}>
  <div class="field">
    <label for="{id}-line"
      >Memory <small>one line, up to {settings.memoryLineChars.toLocaleString()} characters</small></label
    >
    <input id="{id}-line" class="input" bind:this={input} bind:value={line} disabled={busy} />
  </div>
  <div class="field">
    <label for="{id}-details"
      >Details <small>optional: the model reads them when it needs them</small></label
    >
    <textarea id="{id}-details" class="area" bind:value={details} disabled={busy}></textarea>
  </div>
  <div class="field">
    <label for="{id}-place">Applies <small>in a project, also in those inside it</small></label>
    <select id="{id}-place" class="select" bind:value={project} disabled={busy}>
      <option value={null}>Everywhere</option>
      {#each places() as place (place.id)}<option value={place.id}>{place.name}</option>{/each}
    </select>
  </div>
  {#if problem}<p class="serve-problem" role="alert">{problem}</p>{/if}
  <div class="row">
    <button class="sbtn sbtn--primary" type="submit" disabled={busy || !line.trim()}>{save}</button>
    <button class="sbtn" type="button" disabled={busy} onclick={onclose}>Cancel</button>
  </div>
</form>

<style>
  .editor {
    display: grid;
    gap: 12px;
  }
  .serve-problem {
    margin: 0;
    padding: 8px 12px;
    border-radius: 10px;
    background: var(--warn-tint);
    color: var(--warn-text);
    font-size: 13px;
  }
</style>
