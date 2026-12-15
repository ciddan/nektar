<script lang="ts">
  // One value of a document's JSON, edited in place: `holder[at]`, where the holder is the group
  // or list it is in. Text, a number and yes/no have an input; a list its items, each its own
  // field; a group its keys (JsonFields.svelte).
  import Icon from '../Icon.svelte'
  import { blankLike, blankOf, isObject, KINDS, kindOf, type Json, type Kind } from '../json-doc'
  import Switch from '../Switch.svelte'
  import JsonFields from './JsonFields.svelte'
  // a list's items are fields themselves
  // oxlint-disable-next-line import/no-self-import
  import JsonField from './JsonField.svelte'

  let {
    holder,
    at,
    label,
    path,
  }: {
    holder: Record<string, Json> | Json[]
    at: string | number
    /** what the value is called, for its input's label */
    label: string
    path: string
  } = $props()

  const value = $derived((holder as Record<string | number, Json>)[at]!)
  const kind = $derived(kindOf(value))

  function set(next: Json) {
    ;(holder as Record<string | number, Json>)[at] = next
  }

  /** a text's rows: its lines, at least one, at most twelve; it scrolls past them */
  const rows = (text: string) => Math.min(Math.max(text.split('\n').length, 1), 12)

  let itemKind = $state<Kind>('text')

  /** a new item of a list: shaped as its last, or of the kind chosen for an empty list */
  function addItem(list: Json[]) {
    list.push(list.length ? blankLike(list[list.length - 1]!) : blankOf(itemKind))
  }

  function move(list: Json[], from: number, to: number) {
    const [item] = list.splice(from, 1)
    list.splice(to, 0, item!)
  }
</script>

{#if kind === 'text'}
  <textarea
    class="area json-text"
    rows={rows(value as string)}
    aria-label={label}
    value={value as string}
    oninput={(e) => set(e.currentTarget.value)}
  ></textarea>
{:else if kind === 'number'}
  <input
    class="input json-number"
    type="number"
    step="any"
    aria-label={label}
    value={value as number}
    onchange={(e) => {
      if (Number.isFinite(e.currentTarget.valueAsNumber)) set(e.currentTarget.valueAsNumber)
      else e.currentTarget.value = String(value)
    }}
  />
{:else if kind === 'yes/no'}
  <div class="json-switch">
    <Switch on={value as boolean} {label} onchange={set} />
    <span>{value ? 'Yes' : 'No'}</span>
  </div>
{:else if kind === 'empty'}
  <div class="json-empty">
    <span>Empty: make it</span>
    {#each KINDS as choice (choice)}
      <button class="sbtn" onclick={() => set(blankOf(choice))}>{choice}</button>
    {/each}
  </div>
{:else if kind === 'list'}
  {@const list = value as Json[]}
  <div class="json-nested">
    {#each list as _, i (i)}
      <div class="json-item">
        <div class="json-item__head">
          <span class="json-item__place">{i + 1}</span>
          <button class="btn-icon" aria-label="Move {label} {i + 1} up" title="Move up" disabled={i === 0} onclick={() => move(list, i, i - 1)}>
            <Icon name="up" size="sm" />
          </button>
          <button
            class="btn-icon json-item__down"
            aria-label="Move {label} {i + 1} down"
            title="Move down"
            disabled={i === list.length - 1}
            onclick={() => move(list, i, i + 1)}
          >
            <Icon name="up" size="sm" />
          </button>
          <button class="btn-icon json-item__remove" aria-label="Remove {label} {i + 1}" title="Remove" onclick={() => list.splice(i, 1)}>
            <Icon name="x" size="sm" />
          </button>
        </div>
        <JsonField holder={list} at={i} label="{label} {i + 1}" path="{path}[{i}]" />
      </div>
    {/each}
    <div class="json-item__add">
      {#if !list.length}
        <select class="input" aria-label="Kind of {label}'s items" bind:value={itemKind}>
          {#each KINDS as choice (choice)}<option value={choice}>{choice}</option>{/each}
        </select>
      {/if}
      <button class="sbtn" onclick={() => addItem(list)}><Icon name="plus" size="sm" />Add to {label}</button>
    </div>
  </div>
{:else if isObject(value)}
  <div class="json-nested">
    <JsonFields group={value} {path} />
  </div>
{/if}

<style>
  /* as tall as its lines: a name is one, a description a few */
  .json-text {
    min-height: 0;
    field-sizing: content;
    max-height: 18lh;
  }
  .json-number {
    max-width: 180px;
  }
  .json-switch,
  .json-empty,
  .json-item__add {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    font-size: 13px;
    color: var(--ink-muted);
  }
  .json-item__add select.input {
    width: auto;
  }
  .json-nested {
    display: grid;
    gap: 10px;
    padding: 4px 0 4px 12px;
    border-left: 2px solid var(--line);
  }
  .json-item {
    display: grid;
    gap: 6px;
  }
  .json-item__head {
    display: flex;
    align-items: center;
    gap: 2px;
  }
  .json-item__head .btn-icon {
    width: 26px;
    height: 26px;
  }
  .json-item__place {
    margin-right: auto;
    font-size: 12px;
    color: var(--ink-muted);
  }
  .json-item__down :global(svg) {
    transform: rotate(180deg);
  }
  .json-item__remove:hover {
    color: var(--del);
  }
</style>
