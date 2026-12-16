<script lang="ts" generics="T">
  // A list that opens above the message box's caret to choose from while typing: the emoji for a
  // `:smile`, the skills and + menu items for a `/web` (ComposerPickers.svelte). The caret stays
  // in the box: the keys that move through the list and choose are read there, and a click here
  // doesn't take the focus.
  import type { Snippet } from 'svelte'

  let {
    id,
    label,
    items,
    key,
    active,
    onhover,
    left,
    bottom,
    onpick,
    row,
  }: {
    /** the list's id; each row's is it with the row's place after it, for the box's
     * aria-activedescendant */
    id: string
    label: string
    items: readonly T[]
    key: (item: T) => string
    /** the highlighted row's place */
    active: number
    /** the mouse is over a row: it is the highlighted one */
    onhover: (place: number) => void
    /** where it opens: its left edge and its bottom, in pixels within the message box */
    left: number
    bottom: number
    onpick: (item: T) => void
    row: Snippet<[T]>
  } = $props()

  let list: HTMLElement | undefined = $state()

  // the highlighted row stays in sight as the keys move it
  $effect(() => {
    list?.querySelector(`#${id}-${active}`)?.scrollIntoView({ block: 'nearest' })
  })
</script>

<div
  class="picker"
  role="listbox"
  {id}
  aria-label={label}
  style:left="{left}px"
  style:bottom="{bottom}px"
  bind:this={list}
>
  {#each items as item, i (key(item))}
    <div
      id="{id}-{i}"
      class="picker__row"
      role="option"
      tabindex="-1"
      aria-selected={i === active}
      onmousedown={(e) => e.preventDefault()}
      onmousemove={() => onhover(i)}
      onclick={() => onpick(item)}
      onkeydown={() => {}}
    >
      {@render row(item)}
    </div>
  {/each}
</div>

<style>
  .picker {
    position: absolute;
    z-index: 30;
    width: min(340px, 100%);
    max-height: min(300px, 40vh);
    overflow-y: auto;
    padding: 6px;
    border: 1px solid var(--line);
    border-radius: 14px;
    background: var(--surface);
    box-shadow: var(--sh-pop);
  }
  .picker__row {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 7px 10px;
    border-radius: 9px;
    font-size: 14px;
    color: var(--ink-soft);
    white-space: nowrap;
    cursor: pointer;
  }
  .picker__row[aria-selected='true'] {
    background: var(--accent-tint);
    color: var(--ink);
  }
</style>
