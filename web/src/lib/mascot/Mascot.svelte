<script lang="ts">
  // The hummingbird on top of the message box (mascot.ts does the moving).
  import { onMount, untrack } from 'svelte'
  import { chat, type Phase } from '../chat.svelte'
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
