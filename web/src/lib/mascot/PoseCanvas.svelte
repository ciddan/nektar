<script lang="ts">
  // One pose, still, e.g. the logo in the rail.
  import { drawPose } from './draw'
  import type { Pose } from './poses'

  let { pose, scale }: { pose: Pose; scale: number } = $props()

  let canvas: HTMLCanvasElement | undefined = $state()

  $effect(() => {
    const ctx = canvas?.getContext('2d')
    if (!ctx) return
    ctx.clearRect(0, 0, 20 * scale, 20 * scale)
    ctx.drawImage(drawPose(pose, scale, { noGround: true }), 0, 0)
  })
</script>

<canvas bind:this={canvas} width={20 * scale} height={20 * scale} aria-hidden="true"></canvas>
