<script lang="ts">
  // The hummingbird on top of the message box (mascot.ts does the moving).
  import { onMount, untrack } from 'svelte'
  import { chat, type Phase } from '../turn-state.svelte'
  import { Mascot, SIZE, setMascot } from './mascot'

  let el: HTMLDivElement
  let canvas: HTMLCanvasElement
  let bubble: HTMLDivElement
  let mascot: Mascot | null = null

  onMount(() => {
    mascot = new Mascot(el, canvas, bubble)
    setMascot(mascot)
    const stop = mascot.start()
    return () => {
      stop()
      setMascot(null)
      mascot = null
    }
  })

  // he shows what the reply is doing
  let previous: Phase = chat.phase
  $effect(() => {
    const phase = chat.phase
    untrack(() => {
      mascot?.onPhase(phase, previous)
      previous = phase
    })
  })
</script>

<div class="mascot" bind:this={el} role="img" aria-label="Nektar's hummingbird: click him, or drag him">
  <div class="bubble" bind:this={bubble}></div>
  <canvas bind:this={canvas} width={SIZE} height={SIZE}></canvas>
</div>

<style>
  .mascot {
    position: absolute;
    bottom: calc(100% - 1px);
    left: 0;
    width: 60px;
    height: 60px;
    z-index: 6;
    cursor: grab;
    touch-action: none;
    user-select: none;
    -webkit-user-select: none;
  }
  /* mascot.ts sets .dragging and .show */
  .mascot:global(.dragging) {
    cursor: grabbing;
  }
  canvas {
    display: block;
    width: 60px;
    height: 60px;
    image-rendering: pixelated;
  }
  .bubble {
    position: absolute;
    right: 0;
    bottom: calc(100% + 2px);
    transform: scale(0.6);
    transform-origin: bottom right;
    opacity: 0;
    pointer-events: none;
    white-space: nowrap;
    max-width: 300px;
    padding: 6px 11px;
    border: 1.5px solid var(--line);
    border-radius: 10px;
    box-shadow: var(--sh-pop);
    background: var(--surface);
    color: var(--ink);
    font-size: 13px;
    font-weight: 600;
    line-height: 1.35;
    transition:
      opacity 0.15s,
      transform 0.2s var(--ease);
    z-index: 7;
  }
  .bubble::after {
    content: '';
    position: absolute;
    right: 24px;
    top: 100%;
    width: 9px;
    height: 9px;
    background: var(--surface);
    border-right: 1.5px solid var(--line);
    border-bottom: 1.5px solid var(--line);
    transform: translateY(-5px) rotate(45deg);
  }
  .bubble:global(.show) {
    opacity: 1;
    transform: scale(1);
  }
  /* the "z" of his naps: mascot.ts adds it beside him, to the message box's wrapper, so it
     and its animation are global */
  :global(.zz) {
    position: absolute;
    font-family: 'Bytesized', var(--mono);
    font-size: 16px;
    color: var(--accent-text);
    pointer-events: none;
    animation: zz 2.4s linear forwards;
  }
  @keyframes -global-zz {
    from {
      opacity: 0;
      transform: translate(0, 0);
    }
    15% {
      opacity: 0.8;
    }
    to {
      opacity: 0;
      transform: translate(14px, -34px);
    }
  }
</style>
