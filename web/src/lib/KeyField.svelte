<script lang="ts">
  // The key of a service elsewhere. It goes to the server, which keeps it in a file only the user
  // can read, and it is never shown again: the field is emptied as it is saved, and says only
  // whether there is one.
  import type { Snippet } from 'svelte'

  interface Props {
    id: string
    /** there is a key */
    saved: boolean
    /** what the field says when there is none */
    none: string
    disabled: boolean
    /** the key there is can't be forgotten now */
    kept?: boolean
    /** saves a key, or forgets the one there is */
    save: (key: string | null) => unknown
    /** what is said of it under the field */
    children?: Snippet
  }

  let { id, saved, none, disabled, kept = disabled, save, children }: Props = $props()

  function saveKey(field: HTMLInputElement) {
    const key = field.value.trim()
    field.value = ''
    if (key) save(key)
  }
</script>

<div class="field">
  <label for={id}>API key <small>kept in a file only you can read, and never shown again</small></label>
  <div class="row key-row">
    <input
      {id}
      class="input"
      type="password"
      autocomplete="off"
      spellcheck="false"
      placeholder={saved ? 'Saved. Type a new one to replace it' : none}
      {disabled}
      onchange={(e) => saveKey(e.currentTarget)}
    />
    {#if saved}
      <button class="sbtn" disabled={kept} onclick={() => save(null)}>Forget key</button>
    {/if}
  </div>
  {@render children?.()}
</div>

<style>
  .key-row {
    flex-wrap: nowrap;
  }
  .key-row .input {
    flex: 1;
    min-width: 0;
  }
</style>
