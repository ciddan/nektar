<script lang="ts">
  // The drawer one of Settings' sections opens in, from the right over the overview: its card,
  // under the section's name and how it stands. A click beside it, its close button or Escape
  // closes it. It covers Settings only: the rail and the top bar stay in reach.
  import { onMount, type Snippet } from 'svelte'
  import Icon from './Icon.svelte'
  import type { Section } from './settings-sections'

  let {
    section,
    onclose,
    children,
  }: { section: Section; onclose: () => void; children: Snippet } = $props()

  let panel: HTMLElement

  // the drawer takes the focus, and gives it back to what had it (the section's tile)
  onMount(() => {
    const before = document.activeElement
    panel.focus()
    return () => {
      if (before instanceof HTMLElement) before.focus()
    }
  })
</script>

<svelte:window
  onkeydowncapture={(event) => {
    // before the page's own Escape; a dialog over the drawer closes first
    if (event.key !== 'Escape') return
    if (event.target instanceof Element && event.target.closest('dialog[open]')) return
    event.preventDefault()
    onclose()
  }}
/>

<button class="scrim" aria-label="Close" tabindex="-1" onclick={onclose}></button>
<div class="drawer" role="dialog" aria-labelledby="settings-drawer-title" tabindex="-1" bind:this={panel}>
  <header>
    <div>
      <span class="group">{section.group}</span>
      <h2 id="settings-drawer-title">{section.title}</h2>
    </div>
    <button class="close" aria-label="Close {section.title}" onclick={onclose}><Icon name="x" /></button>
  </header>
  <div class="body">
    {@render children()}
  </div>
</div>

<style>
  .scrim {
    position: absolute;
    z-index: 20;
    inset: 0;
    border: 0;
    background: rgb(0 0 0 / 45%);
    cursor: default;
    animation: fade 0.2s var(--ease);
  }
  .drawer {
    position: absolute;
    z-index: 21;
    top: 0;
    right: 0;
    bottom: 0;
    display: flex;
    flex-direction: column;
    width: min(600px, 100%);
    border-left: 1px solid var(--line);
    background: var(--surface);
    box-shadow: var(--sh-pop);
    outline: none;
    animation: slide 0.22s var(--ease);
  }
  @keyframes slide {
    from {
      translate: 40% 0;
      opacity: 0;
    }
  }
  @keyframes fade {
    from {
      opacity: 0;
    }
  }
  header {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    padding: 18px 20px 14px;
    border-bottom: 1px solid var(--line-soft);
  }
  .group {
    font-size: 11.5px;
    font-weight: 700;
    letter-spacing: 0.07em;
    text-transform: uppercase;
    color: var(--ink-muted);
  }
  h2 {
    margin: 2px 0 0;
    font-size: 19px;
    font-weight: 800;
  }
  .close {
    display: grid;
    flex: none;
    place-items: center;
    width: 36px;
    height: 36px;
    border: 1px solid var(--line);
    border-radius: 10px;
    background: none;
    color: var(--icon);
    cursor: pointer;
  }
  .close:hover {
    background: var(--surface-2);
  }
  .body {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    overscroll-behavior: contain;
    padding: 18px 20px 28px;
  }
  /* the section's card, without the frame and the heading the drawer has already */
  .body :global(> .card) {
    padding: 0;
    border: 0;
    border-radius: 0;
    background: none;
  }
  .body :global(> .card > .h2) {
    display: none;
  }
</style>
