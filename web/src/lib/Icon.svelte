<script lang="ts">
  // An icon from Sprite.svelte.
  let { name, size = '' }: { name: string; size?: '' | 'sm' | 'xs' } = $props()
</script>

<svg class="ic" class:ic--sm={size === 'sm'} class:ic--xs={size === 'xs'} aria-hidden="true"
  ><use href="#i-{name}" /></svg
>
