<script lang="ts">
  // The attachments waiting above the message box, each with a button that takes it off.
  import { attachments, docLabel, remove } from './attachments.svelte'
  import Icon from './Icon.svelte'
  import { storedImage } from './stored-image'

  const short = (name: string, max: number) => (name.length > max ? name.slice(0, max - 1) + '…' : name)
</script>

{#if attachments.docs.length || attachments.images.length || attachments.readingImages}
  <div class="composer-chips">
    {#each attachments.docs as d (d.id)}
      <span class="cchip" title={d.note || d.name}>
        <Icon name="file" size="sm" />{short(d.name, 36)}<small class="dlab">{docLabel(d)}</small>
        <button title="Remove the document" onclick={() => remove(d.id)}><Icon name="x" size="xs" /></button>
      </span>
    {/each}
    {#each attachments.images as image (image.id)}
      <span class="cchip" title={image.name}>
        <img class="thumb" use:storedImage={image.hash} alt="" />{short(image.name, 28)}
        <button title="Remove the image" onclick={() => remove(image.id)}><Icon name="x" size="xs" /></button>
      </span>
    {/each}
    {#if attachments.readingImages}
      <span class="cchip"><Icon name="image" size="sm" /><small class="dlab">reading...</small></span>
    {/if}
  </div>
{/if}
