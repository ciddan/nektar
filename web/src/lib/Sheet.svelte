<script lang="ts">
  // A sheet that slides up from the bottom of a phone's screen, over the page, where a thumb
  // reaches it. A tap beside it, a swipe down on its handle or Escape closes it.
  import { onMount, type Snippet } from 'svelte'

  let { label, onclose, children }: { label: string; onclose: () => void; children: Snippet } =
    $props()

  let panel: HTMLDivElement
  /** how far the sheet has been pulled down, in pixels */
  let pulled = $state(0)
  let dragFrom = $state<number | null>(null)

  // the sheet takes the focus, and gives it back to what had it
  onMount(() => {
    const before = document.activeElement
    panel.focus()
    return () => {
      if (before instanceof HTMLElement) before.focus()
    }
  })

  function grab(event: PointerEvent) {
    dragFrom = event.clientY
    ;(event.currentTarget as HTMLElement).setPointerCapture(event.pointerId)
  }

  function drag(event: PointerEvent) {
    if (dragFrom !== null) pulled = Math.max(0, event.clientY - dragFrom)
  }

  /** Let go: pulled far enough, the sheet closes; otherwise it goes back up. */
  function release() {
    if (dragFrom === null) return
    dragFrom = null
    if (pulled > Math.min(80, panel.offsetHeight / 3)) onclose()
    else pulled = 0
  }
</script>

<svelte:window
  onkeydowncapture={(event) => {
    // before the page's own Escape, which would stop a reply; a dialog over the sheet (a picture
    // shown large) closes first
    if (event.key !== 'Escape') return
    if (event.target instanceof Element && event.target.closest('dialog[open]')) return
    event.preventDefault()
    onclose()
  }}
/>

<button class="scrim" aria-label="Close" tabindex="-1" onclick={onclose}></button>
<div
  class="sheet"
  class:dragging={dragFrom !== null}
  role="dialog"
  aria-modal="true"
  aria-label={label}
  tabindex="-1"
  style:translate={pulled ? `0 ${pulled}px` : null}
  bind:this={panel}
>
  <div
    class="sheet__handle"
    aria-hidden="true"
    onpointerdown={grab}
    onpointermove={drag}
    onpointerup={release}
    onpointercancel={release}
  >
    <i></i>
  </div>
  {@render children()}
</div>

<style>
  .scrim {
    position: fixed;
    z-index: 50;
    inset: 0;
    border: 0;
    background: rgb(0 0 0 / 45%);
    cursor: pointer;
  }
  .sheet {
    position: fixed;
    z-index: 51;
    left: 0;
    right: 0;
    bottom: 0;
    max-height: 85dvh;
    overflow-y: auto;
    overscroll-behavior: contain;
    padding: 0 10px calc(16px + env(safe-area-inset-bottom));
    border-top: 1px solid var(--line);
    border-radius: 20px 20px 0 0;
    background: var(--surface);
    box-shadow: var(--sh-pop);
    outline: none;
    animation: rise 0.22s var(--ease);
    transition: translate 0.18s var(--ease);
  }
  .sheet.dragging {
    transition: none;
  }
  @keyframes rise {
    from {
      translate: 0 40%;
      opacity: 0;
    }
  }
  /* the strip at the top a finger pulls down */
  .sheet__handle {
    position: sticky;
    top: 0;
    z-index: 1;
    display: grid;
    place-items: center;
    height: 26px;
    margin: 0 -10px;
    background: var(--surface);
    touch-action: none;
    cursor: grab;
  }
  .sheet__handle i {
    width: 38px;
    height: 4px;
    border-radius: 2px;
    background: var(--line);
  }
</style>
