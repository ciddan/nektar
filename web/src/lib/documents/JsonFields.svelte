<script lang="ts">
  // A group of a document's JSON (an object): each key with its value's editor, and a row to
  // add a key. The document as a whole is one, at the top.
  import Icon from '../Icon.svelte'
  import { blankOf, KINDS, type Kind, type JsonObject } from '../json-doc'
  import JsonField from './JsonField.svelte'

  let { group, path = '$' }: { group: JsonObject; path?: string } = $props()

  let newKey = $state('')
  let newKind = $state<Kind>('text')
  /** the key whose × was clicked, asking before it goes */
  let removing = $state<string | null>(null)

  const keyTaken = $derived(Object.hasOwn(group, newKey.trim()))

  function add() {
    const key = newKey.trim()
    if (!key || keyTaken) return
    group[key] = blankOf(newKind)
    newKey = ''
  }

  function remove(key: string) {
    delete group[key]
    removing = null
  }
</script>

<div class="json-group">
  {#each Object.keys(group) as key (key)}
    <div class="json-entry">
      <div class="json-entry__head">
        <span class="json-entry__key" title="{path}.{key}">{key}</span>
        {#if removing === key}
          <span class="json-entry__ask">Remove {key}?</span>
          <button class="sbtn json-entry__remove" onclick={() => remove(key)}>Remove</button>
          <button class="sbtn" onclick={() => (removing = null)}>Keep</button>
        {:else}
          <button class="btn-icon json-entry__remove" aria-label={'Remove ' + key} title="Remove" onclick={() => (removing = key)}>
            <Icon name="x" size="sm" />
          </button>
        {/if}
      </div>
      <JsonField holder={group} at={key} label={key} path="{path}.{key}" />
    </div>
  {/each}

  <form
    class="json-add"
    onsubmit={(e) => {
      e.preventDefault()
      add()
    }}
  >
    <input class="input" placeholder="New field" aria-label="New field's name" bind:value={newKey} />
    <select class="input" aria-label="New field's kind" bind:value={newKind}>
      {#each KINDS as kind (kind)}<option value={kind}>{kind}</option>{/each}
    </select>
    <button class="sbtn" disabled={!newKey.trim() || keyTaken}><Icon name="plus" size="sm" />Add field</button>
    {#if keyTaken}<small class="json-add__taken">{newKey.trim()} is there already</small>{/if}
  </form>
</div>

<style>
  .json-group {
    display: grid;
    gap: 12px;
  }
  .json-entry {
    display: grid;
    gap: 6px;
  }
  .json-entry__head {
    display: flex;
    align-items: center;
    gap: 8px;
    min-height: 30px;
  }
  .json-entry__key {
    margin-right: auto;
    font-size: 13px;
    font-weight: 600;
    color: var(--ink-soft);
    overflow-wrap: anywhere;
  }
  .json-entry__ask {
    font-size: 13px;
    color: var(--ink-muted);
  }
  .json-entry__head .btn-icon {
    width: 28px;
    height: 28px;
  }
  .json-entry__remove:hover {
    color: var(--del);
  }
  .json-add {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  .json-add .input {
    width: auto;
    flex: 1 1 140px;
  }
  .json-add select.input {
    flex: 0 0 110px;
  }
  .json-add__taken {
    color: var(--ink-muted);
    font-size: 12px;
  }
</style>
