<script lang="ts">
  // How much of the model's context is in use, as a small pie in a circle, in the colour of the
  // text around it. A pie rather than an arc, which would look like a spinner.
  let { share }: { share: number } = $props()

  // a circle half the pie's radius, its stroke as wide as the pie: its dashes are the slices
  const RADIUS = 3.5
  const ROUND = 2 * Math.PI * RADIUS
</script>

<svg class="ring" viewBox="0 0 20 20" aria-hidden="true">
  <circle class="ring__edge" cx="10" cy="10" r="8.75" />
  <circle
    class="ring__fill"
    cx="10"
    cy="10"
    r={RADIUS}
    stroke-dasharray="{share * ROUND} {ROUND}"
    transform="rotate(-90 10 10)"
  />
</svg>

<style>
  .ring {
    width: 20px;
    height: 20px;
    flex: none;
  }
  .ring circle {
    fill: none;
    stroke: currentColor;
  }
  .ring__edge {
    stroke-width: 1.5;
  }
  .ring__fill {
    stroke-width: 7;
  }
</style>
